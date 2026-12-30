use std::cell::Cell;
use std::pin::Pin;
use std::rc::Rc;

use adw::prelude::*;
use adw::subclass::prelude::*;
use futures::stream::Stream;
use gtk::{gdk, gio, glib};
use ntfy_daemon::NtfyHandle;
use ntfy_daemon::models;
use tracing::{debug, error, info, warn};

use gettextrs::gettext;

use crate::config::{APP_ID, PKGDATADIR, PROFILE, RELEASE_VERSION, VERSION};
use crate::tray;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

// Unlock feature
use crate::widgets::NtfyrWindow;

fn has_ntfy_scheme(value: &str) -> bool {
    value
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("ntfy://"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NtfyDeepLink {
    server: String,
    topic: String,
    display_name: Option<String>,
}

/// Parse the ntfy Android-style deep-link format documented at
/// https://docs.ntfy.sh/subscribe/phone/#subscribe-from-your-web-app
///
/// Supported forms:
///   ntfy://host/topic
///   ntfy://host/topic?display=My+Topic
///   ntfy://host/topic?secure=false
fn parse_ntfy_deep_link(value: &str) -> Result<NtfyDeepLink, String> {
    let parsed = url::Url::parse(value).map_err(|e| format!("invalid ntfy URI: {e}"))?;

    if parsed.scheme() != "ntfy" {
        return Err("URI scheme must be ntfy".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("credentials are not allowed in ntfy URIs".to_string());
    }
    if parsed.fragment().is_some() {
        return Err("fragments are not supported in ntfy URIs".to_string());
    }

    let host = match parsed.host() {
        Some(url::Host::Domain(host)) => host.to_string(),
        Some(url::Host::Ipv4(host)) => host.to_string(),
        Some(url::Host::Ipv6(host)) => format!("[{host}]"),
        None => return Err("ntfy URI is missing a host".to_string()),
    };

    let segments: Vec<_> = parsed
        .path_segments()
        .ok_or_else(|| "ntfy URI is missing a topic".to_string())?
        .collect();
    if segments.len() != 1 || segments[0].is_empty() {
        return Err("ntfy URI must contain exactly one topic".to_string());
    }
    let topic = segments[0].to_string();
    models::validate_topic(&topic).map_err(|_| "ntfy URI contains an invalid topic".to_string())?;

    let mut secure = true;
    let mut display_name = None;
    for (key, value) in parsed.query_pairs() {
        match key.as_ref() {
            "secure" => {
                secure = !(value.eq_ignore_ascii_case("false") || value == "0");
            }
            "display" if !value.is_empty() => {
                display_name = Some(value.into_owned());
            }
            _ => {}
        }
    }

    let scheme = if secure { "https" } else { "http" };
    let authority = match parsed.port() {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    };
    // Parse as HTTP(S) to normalize the host and remove default ports.
    let canonical = url::Url::parse(&authority)
        .map_err(|_| "ntfy URI contains an invalid server".to_string())?;
    if canonical.host().is_none()
        || !canonical.username().is_empty()
        || canonical.password().is_some()
        || canonical.path() != "/"
        || canonical.query().is_some()
        || canonical.fragment().is_some()
    {
        return Err("ntfy URI contains an invalid server".to_string());
    }
    let server = canonical.origin().ascii_serialization();

    Ok(NtfyDeepLink {
        server,
        topic,
        display_name,
    })
}

/// True if `url` is a plain http(s) URL safe to hand to an external handler.
/// Rejects non-http schemes (file:, tel:, mailto:, …) that a server-controlled
/// action could otherwise abuse.
fn is_safe_http_url(url: &str) -> bool {
    matches!(
        url::Url::parse(url).map(|u| u.scheme().to_owned()),
        Ok(scheme) if scheme == "http" || scheme == "https"
    )
}

/// Stricter check for outbound HTTP actions the app issues itself: requires
/// http(s) and blocks loopback / private / link-local hosts to limit SSRF into
/// local or intranet services.
fn is_safe_outbound_url(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    if u.scheme() != "http" && u.scheme() != "https" {
        return false;
    }
    match u.host() {
        Some(url::Host::Ipv4(ip)) => {
            !(ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast())
        }
        Some(url::Host::Ipv6(ip)) => !(ip.is_loopback() || ip.is_unspecified()),
        Some(url::Host::Domain(d)) => {
            let d = d.to_ascii_lowercase();
            d != "localhost" && !d.ends_with(".localhost")
        }
        None => false,
    }
}

/// Portal action name reported for a click on the notification body. Set as
/// the `default-action` of every portal notification so backends (e.g. GNOME
/// Shell) emit `ActionInvoked` with this name instead of only activating the
/// app.
const NOTIFICATION_DEFAULT_ACTION: &str = "default";

/// What to do for a desktop notification activation. Decided on the portal
/// listener task and carried out on the GLib main thread, so it holds only
/// plain `Send` data.
enum NotificationActivation {
    /// Open a URL resolved from the body click or a View button. Still
    /// validated with [`is_safe_http_url`] before launching.
    OpenUrl(String),
    /// Server-defined HTTP button; routed through `handle_message_action`.
    Http(models::Action),
    /// Nothing to open: bring the window forward.
    PresentWindow,
}

/// Map a portal `ActionInvoked` name (plus the click URL stored for that
/// notification id) to the activation to perform.
fn notification_activation(action_name: &str, stored_click: Option<&str>) -> NotificationActivation {
    let open_or_present = |url: Option<String>| {
        url.map_or(NotificationActivation::PresentWindow, NotificationActivation::OpenUrl)
    };
    // Body click: reported as our `default-action` name, or as an empty /
    // whitespace-only name by some backends. Never JSON.
    if action_name.trim().is_empty() || action_name == NOTIFICATION_DEFAULT_ACTION {
        return open_or_present(models::resolve_activation("", stored_click));
    }
    // Buttons carry the serialized `models::Action` as their action name.
    match serde_json::from_str::<models::Action>(action_name) {
        Ok(action @ models::Action::Http { .. }) => NotificationActivation::Http(action),
        Ok(models::Action::View { .. }) => {
            open_or_present(models::resolve_activation(action_name, stored_click))
        }
        _ => NotificationActivation::PresentWindow,
    }
}

/// Issue a (user-confirmed) server-defined HTTP action request off the main
/// thread.
fn issue_http_action(
    method: String,
    url: String,
    body: String,
    headers: std::collections::HashMap<String, String>,
) {
    gio::spawn_blocking(move || {
        let agent = ureq::Agent::new_with_config(Default::default());

        macro_rules! set_headers {
            ($req:expr) => {{
                let mut r = $req;
                for (k, v) in headers.iter() {
                    r = r.header(k, v);
                }
                r
            }};
        }

        let res = match method.as_str() {
            "GET" => set_headers!(agent.get(url.as_str())).call(),
            "POST" => set_headers!(agent.post(url.as_str())).send(body.as_bytes()),
            "PUT" => set_headers!(agent.put(url.as_str())).send(body.as_bytes()),
            "DELETE" => set_headers!(agent.delete(url.as_str())).call(),
            "HEAD" => set_headers!(agent.head(url.as_str())).call(),
            "PATCH" => set_headers!(agent.patch(url.as_str())).send(body.as_bytes()),
            "OPTIONS" => set_headers!(agent.options(url.as_str())).call(),
            "TRACE" => set_headers!(agent.trace(url.as_str())).call(),
            _ => set_headers!(agent.get(url.as_str())).call(),
        };
        if let Err(e) = res {
            error!(error = ?e, "Error sending request");
        }
    });
}

mod imp {
    use std::cell::RefCell;

    use glib::WeakRef;
    use once_cell::sync::OnceCell;

    use super::*;

    #[derive(Default)]
    pub struct NtfyrApplication {
        pub window: RefCell<WeakRef<NtfyrWindow>>,
        pub hold_guard: OnceCell<gio::ApplicationHoldGuard>,
        pub ntfy: OnceCell<NtfyHandle>,
        pub tray: OnceCell<ksni::Handle<tray::NtfyrTray>>,
        pub tray_visible: Arc<AtomicBool>,
        pub tray_has_unread: Arc<AtomicBool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NtfyrApplication {
        const NAME: &'static str = "NtfyrApplication";
        type Type = super::NtfyrApplication;
        type ParentType = adw::Application;
    }

    impl ObjectImpl for NtfyrApplication {}

    impl ApplicationImpl for NtfyrApplication {
        fn activate(&self) {
            debug!("AdwApplication<NtfyrApplication>::activate");
            self.parent_activate();

            let app = self.obj();
            let settings = gio::Settings::new(crate::config::APP_ID);
            let start_in_background = settings.boolean("start-in-background");

            // already_running is true when this is a re-activation of a running instance
            // (e.g. user clicks the app icon while it's in the tray).
            let already_running = self.hold_guard.get().is_some();
            let has_window = app.imp().window.borrow().upgrade().is_some();

            // On re-activation always bring the window forward.
            // Only suppress the window on the very first launch when start-in-background is set.
            if already_running || !start_in_background || has_window {
                app.ensure_window_present();
            } else {
                debug!("Starting in background as requested by preferences");
                app.ensure_rpc_running();
            }
        }

        fn startup(&self) {
            debug!("AdwApplication<NtfyrApplication>::startup");
            self.parent_startup();
            let app = self.obj();

            // Set icons for shell
            gtk::Window::set_default_icon_name(APP_ID);

            // Spawn tray
            let visible = app.imp().tray_visible.clone();
            let has_unread = app.imp().tray_has_unread.clone();
            if let Ok(handle) = crate::tray::spawn_tray(visible, has_unread) {
                app.imp().tray.set(handle).ok();
            } else {
                warn!("Failed to spawn tray icon");
            }

            app.setup_css();
            app.setup_gactions();
            app.setup_accels();
            // Sync Autostart Action
            let action_sync_autostart =
                gio::SimpleAction::new("sync-autostart", Some(glib::VariantTy::BOOLEAN));
            action_sync_autostart.connect_activate(|_, parameter| {
                let enabled = parameter.unwrap().get::<bool>().unwrap();
                crate::async_utils::RUNTIME.spawn(async move {
                    // Call the static helper method on the wrapper type
                    if let Err(e) = super::NtfyrApplication::run_in_background(enabled).await {
                        warn!("Failed to sync autostart: {}", e);
                    }
                });
            });
            app.add_action(&action_sync_autostart);

            // Initial Sync
            let settings = gio::Settings::new(APP_ID);
            let enabled = settings.boolean("run-on-startup");
            app.activate_action("sync-autostart", Some(&enabled.to_variant()));
        }

        fn command_line(&self, command_line: &gio::ApplicationCommandLine) -> glib::ExitCode {
            debug!("AdwApplication<NtfyrApplication>::command_line");
            let arguments = command_line.arguments();
            let is_daemon = arguments.get(1).map(|x| x.to_str()) == Some(Some("--daemon"));
            let ntfy_uri = arguments
                .iter()
                .skip(1)
                .filter_map(|arg| arg.to_str())
                .find(|arg| has_ntfy_scheme(arg))
                .map(str::to_owned);
            let app = self.obj();

            // Capture whether the primary instance was already running BEFORE we
            // touch hold_guard, so we can distinguish first launch from a CLI
            // reactivation of an existing background instance.
            let already_running = self.hold_guard.get().is_some();
            if !already_running {
                app.ensure_rpc_running();
            }

            // We don't trigger autostart sync here to match Karere's behavior.
            // Startup (primary instance) handles it via the action.

            let settings = gio::Settings::new(crate::config::APP_ID);

            if is_daemon {
                return glib::ExitCode::SUCCESS;
            }

            if let Some(uri) = ntfy_uri {
                // A deep link is an explicit request to interact with the app, so
                // always present the window even when start-in-background is set.
                app.ensure_window_present();
                match parse_ntfy_deep_link(&uri) {
                    Ok(link) => {
                        let parent = app.main_window();
                        if parent.is_locked() {
                            return glib::ExitCode::SUCCESS;
                        }
                        let mut body = format!(
                            "{} {}\n{} {}",
                            gettext("Server:"),
                            link.server,
                            gettext("Topic:"),
                            link.topic,
                        );
                        if link.server.starts_with("http://") {
                            body.push_str(&format!(
                                "\n\n{}",
                                gettext(
                                    "Warning: This subscription uses unencrypted HTTP. Credentials and notifications may be exposed in transit."
                                )
                            ));
                        }

                        let dialog = adw::AlertDialog::new(
                            Some(&gettext("Subscribe to Topic?")),
                            Some(&body),
                        );
                        dialog.add_response("cancel", &gettext("Cancel"));
                        dialog.add_response("subscribe", &gettext("Subscribe"));
                        dialog.set_response_appearance(
                            "subscribe",
                            adw::ResponseAppearance::Suggested,
                        );
                        dialog.set_default_response(Some("cancel"));
                        dialog.set_close_response("cancel");

                        glib::MainContext::default().spawn_local(async move {
                            if parent.is_locked() {
                                return;
                            }
                            let response = dialog.choose_future(Some(&parent)).await;
                            if response == "subscribe" && !parent.is_locked() {
                                parent.subscribe_from_deep_link(
                                    link.server,
                                    link.topic,
                                    link.display_name,
                                );
                            }
                        });
                    }
                    Err(e) => warn!(error = %e, "ignoring invalid ntfy deep link"),
                }
                return glib::ExitCode::SUCCESS;
            }

            let start_in_background = settings.boolean("start-in-background");
            let has_window = app.imp().window.borrow().upgrade().is_some();

            // start-in-background only suppresses the window on the very first
            // launch (e.g. XDG autostart at login). Any subsequent CLI invocation
            // -- including launcher activations against a background primary
            // instance -- must always present a window, mirroring the semantics
            // of the `activate` handler above.
            if already_running || !start_in_background || has_window {
                app.ensure_window_present();
            } else {
                debug!("Starting in background from command line as requested by preferences");
            }

            glib::ExitCode::SUCCESS
        }
    }

    impl GtkApplicationImpl for NtfyrApplication {}
    impl AdwApplicationImpl for NtfyrApplication {}
}

glib::wrapper! {
    pub struct NtfyrApplication(ObjectSubclass<imp::NtfyrApplication>)
        @extends gio::Application, gtk::Application, adw::Application,
        @implements gio::ActionMap, gio::ActionGroup;
}

impl NtfyrApplication {
    fn ensure_window_present(&self) {
        if let Some(window) = self.imp().window.borrow().upgrade() {
            window.present();
            return;
        }
        self.build_window();
        self.main_window().present();
    }

    fn main_window(&self) -> NtfyrWindow {
        self.imp().window.borrow().upgrade().unwrap()
    }

    fn setup_gactions(&self) {
        // Quit
        let action_quit = gio::ActionEntry::builder("quit")
            .activate(move |app: &Self, _, _| {
                // This is needed to trigger the delete event and saving the window state
                if let Some(win) = app.imp().window.borrow().upgrade() {
                    let _ = win.save_window_size();
                    win.close();
                }
                app.quit();
                std::process::exit(0);
            })
            .build();

        // About
        let action_about = gio::ActionEntry::builder("about")
            .activate(|app: &Self, _, _| {
                app.show_about_dialog();
            })
            .build();

        let action_preferences = gio::ActionEntry::builder("preferences")
            .activate(|app: &Self, _, _| {
                app.show_preferences();
            })
            .build();

        let message_action = gio::ActionEntry::builder("message-action")
            .parameter_type(Some(&glib::VariantTy::STRING))
            .activate(|app: &Self, _, params| {
                let Some(params) = params else {
                    return;
                };
                let Some(s) = params.str() else {
                    warn!("action is not a string");
                    return;
                };
                let Ok(action) = serde_json::from_str(s) else {
                    error!("invalid action json");
                    return;
                };
                app.handle_message_action(action);
            })
            .build();
        let action_shortcuts = gio::ActionEntry::builder("shortcuts")
            .activate(|app: &Self, _, _| {
                app.show_shortcuts();
            })
            .build();

        let action_purge_default = gio::ActionEntry::builder("purge-default-server")
            .activate(|app: &Self, _, _| {
                if let Some(win) = app.imp().window.borrow().upgrade() {
                    win.purge_default_server_topics();
                }
            })
            .build();

        self.add_action_entries([
            action_quit,
            action_about,
            action_shortcuts,
            action_preferences,
            message_action,
            action_purge_default,
        ]);

        let action_toggle_window = gio::ActionEntry::builder("toggle-window")
            .activate(move |app: &Self, _, _| {
                if let Some(win) = app.imp().window.borrow().upgrade() {
                    if win.is_visible() {
                        win.set_visible(false);
                    } else {
                        win.present();
                    }
                } else {
                    app.ensure_window_present();
                }
            })
            .build();
        self.add_action_entries([action_toggle_window]);
    }

    fn handle_message_action(&self, action: models::Action) {
        match action {
            models::Action::View { url, .. } => {
                // `url` is server-controlled. Only hand http(s) URIs to the
                // external handler — never file:, tel:, mailto:, or other
                // schemes a malicious message could abuse.
                if !is_safe_http_url(&url) {
                    warn!(url = %url, "refusing to open view action with non-http(s) url");
                    return;
                }
                gtk::UriLauncher::builder().uri(url.clone()).build().launch(
                    gtk::Window::NONE,
                    gio::Cancellable::NONE,
                    |_| {},
                );
            }
            models::Action::Http {
                method,
                url,
                body,
                headers,
                ..
            } => {
                // The destination URL, method, headers and body are entirely
                // server-controlled. Block non-http(s) schemes and local /
                // private / link-local targets to limit SSRF into local
                // services, then require explicit user confirmation showing the
                // real target before issuing the request.
                if !is_safe_outbound_url(&url) {
                    warn!(url = %url, "refusing http action to unsafe or non-http(s) url");
                    return;
                }
                let parent = self.imp().window.borrow().upgrade();
                let dialog = adw::AlertDialog::new(
                    Some(&gettext("Send HTTP Request?")),
                    Some(&format!("{} {}", method, url)),
                );
                dialog.add_response("cancel", &gettext("Cancel"));
                dialog.add_response("send", &gettext("Send"));
                dialog.set_response_appearance("send", adw::ResponseAppearance::Suggested);
                dialog.set_default_response(Some("cancel"));
                dialog.set_close_response("cancel");
                glib::MainContext::default().spawn_local(async move {
                    let response = dialog.choose_future(parent.as_ref()).await;
                    if response == "send" {
                        issue_http_action(method, url, body, headers);
                    }
                });
            }
            _ => {}
        }
    }

    /// Carry out a desktop notification activation (main thread only).
    fn handle_notification_activation(&self, activation: NotificationActivation) {
        match activation {
            NotificationActivation::Http(action) => self.handle_message_action(action),
            NotificationActivation::OpenUrl(url) => {
                // `url` is server-controlled: only hand http(s) URIs to the
                // external handler, otherwise just present the window.
                let url = url.trim();
                if url.is_empty() || !is_safe_http_url(url) {
                    warn!(url = %url, "refusing to open notification url with non-http(s) scheme");
                    self.ensure_window_present();
                    return;
                }
                gtk::UriLauncher::new(url).launch(
                    gtk::Window::NONE,
                    gio::Cancellable::NONE,
                    |_| {},
                );
            }
            NotificationActivation::PresentWindow => self.ensure_window_present(),
        }
    }

    // Sets up keyboard shortcuts
    fn setup_accels(&self) {
        self.set_accels_for_action("app.quit", &["<Control>q"]);
        self.set_accels_for_action("window.close", &["<Control>w"]);
        self.set_accels_for_action("app.shortcuts", &["<Control>question"]);
        self.set_accels_for_action("app.preferences", &["<Control>comma"]);
        self.set_accels_for_action("app.about", &["F1"]);
        self.set_accels_for_action("win.add-topic", &["<Control>n"]);
        self.set_accels_for_action("win.search", &["<Control>f"]);
        self.set_accels_for_action("win.clear-notifications", &["<Control><Shift>k"]);
    }

    fn setup_css(&self) {
        let provider = gtk::CssProvider::new();
        provider.load_from_resource("/io/github/tobagin/Ntfyr/style.css");
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    }

    fn show_about_dialog(&self) {
        let dialog = adw::AboutDialog::from_appdata(
            "/io/github/tobagin/Ntfyr/io.github.tobagin.Ntfyr.metainfo.xml",
            Some(RELEASE_VERSION),
        );
        dialog.set_version(VERSION);

        dialog.add_link(
            &gettext("Support Questions"),
            "https://github.com/tobagin/Ntfyr/discussions",
        );

        // "Name https://…" makes the name a clickable link in the Credits page.
        dialog.set_developers(&[
            "Tobagin https://github.com/tobagin",
            "Ranfdev https://github.com/ranfdev",
            "DataArchitectPro https://github.com/DataArchitectPro",
        ]);
        dialog.set_designers(&[
            "Tobagin https://github.com/tobagin",
            "Ranfdev https://github.com/ranfdev",
        ]);
        dialog.add_credit_section(
            Some(&gettext("Acknowledgements")),
            &[
                "GTK4 https://gtk.org",
                "Libadwaita https://gitlab.gnome.org/GNOME/libadwaita",
                "ntfy https://github.com/binwiederhier/ntfy",
                "gettext-rs https://github.com/gettext-rs/gettext-rs",
            ],
        );

        dialog.set_copyright(&gettext("© 2019-2026 The Ntfyr Team"));
        dialog.set_license_type(gtk::License::Gpl30);

        if let Some(w) = self.imp().window.borrow().upgrade() {
            dialog.present(Some(&w));
        }
    }

    fn show_shortcuts(&self) {
        let builder = gtk::Builder::from_resource("/io/github/tobagin/Ntfyr/gtk/help-overlay.ui");
        let dialog: adw::ShortcutsDialog = builder
            .object("help_overlay")
            .expect("shortcuts.ui MUST have help_overlay object");
        if let Some(w) = self.imp().window.borrow().upgrade() {
            dialog.present(Some(&w));
        }
    }

    fn show_preferences(&self) {
        let win = crate::widgets::NtfyrPreferences::new(
            self.main_window().imp().notifier.get().unwrap().clone(),
        );
        win.present(Some(&self.main_window()));
    }

    pub fn run(&self) -> glib::ExitCode {
        info!(app_id = %APP_ID, version = %VERSION, profile = %PROFILE, datadir = %PKGDATADIR, "running");

        glib::ExitCode::from(self.run_with_args(&std::env::args().collect::<Vec<_>>()))
    }

    async fn run_in_background(autostart: bool) -> anyhow::Result<()> {
        info!(
            autostart_request = autostart,
            "Initiating background portal request via ashpd"
        );

        let request = ashpd::desktop::background::Background::request()
            .reason("Receive notifications in the background")
            .auto_start(autostart);

        request.send().await?;

        info!("Background portal request initiated");

        // Set status for GNOME Background Apps
        // Currently ashpd doesn't expose SetStatus directly on Background proxy helper easily?
        // Actually it might not be needed if RequestBackground works.
        // Karere doesn't seem to set status in the snippet I saw?
        // But Ntfyr did.
        // We can use zbus for status if needed, or rely on Background portal.
        // Let's stick to what ashpd provides. If SetStatus is needed we can add it later.
        // However, ashpd 0.12 might implicitly handle things?
        // Let's check if we can set status via ashpd or if we should just drop it for now (Karere doesn't seem to use it in the snippet).
        // Actually, if we look at Karere usage, it just calls `request()`.

        Ok(())
    }

    fn ensure_rpc_running(&self) {
        let dbpath = glib::user_data_dir().join("io.github.tobagin.Ntfyr.sqlite");
        info!(database_path = %dbpath.display());

        // Here I'm sending notifications to the desktop environment and listening for network changes.
        // This should have been inside ntfy-daemon, but using portals from another thread causes the error
        // `Invalid client serial` and it's broken.
        // Until https://github.com/flatpak/xdg-dbus-proxy/issues/46 is solved, I have to handle these things
        // in the main thread. Uff.

        let (s, r) = async_channel::unbounded::<models::Notification>();

        let (ui_tx, ui_rx) = async_channel::unbounded::<()>();

        // Activations are decided on the portal listener task and carried out
        // here on the main thread (GTK objects are not `Send`).
        let (activation_tx, activation_rx) = async_channel::unbounded::<NotificationActivation>();

        // Portal notification_id -> click URL, written by the send loop and
        // read by the action listener. Never hold the lock across `.await`.
        let click_urls = Arc::new(std::sync::Mutex::new(models::ClickUrlMap::default()));

        let app_weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            while let Ok(_) = ui_rx.recv().await {
                if let Some(app) = app_weak.upgrade() {
                    app.set_unread(true);
                }
            }
        });

        let app_weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            while let Ok(activation) = activation_rx.recv().await {
                if let Some(app) = app_weak.upgrade() {
                    app.handle_notification_activation(activation);
                }
            }
        });

        let listener_click_urls = click_urls.clone();
        crate::async_utils::RUNTIME.spawn(async move {
            use futures::StreamExt;

            // `NotificationProxy` is not `Clone`; a second proxy shares ashpd's
            // session connection, so it sees the sender proxy's ActionInvoked.
            let proxy = match ashpd::desktop::notification::NotificationProxy::new().await {
                Ok(p) => p,
                Err(e) => {
                    error!("Failed to create notification action proxy: {}", e);
                    return;
                }
            };
            let actions = match proxy.receive_action_invoked().await {
                Ok(actions) => actions,
                Err(e) => {
                    error!("Failed to listen for notification actions: {}", e);
                    return;
                }
            };
            let mut actions = std::pin::pin!(actions);
            while let Some(invoked) = actions.next().await {
                debug!(id = invoked.id(), "notification activated");
                let stored_click = listener_click_urls
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(invoked.id())
                    .map(str::to_owned);
                let activation = notification_activation(invoked.name(), stored_click.as_deref());
                if activation_tx.send(activation).await.is_err() {
                    break;
                }
            }
        });

        crate::async_utils::RUNTIME.spawn(async move {
            // Create the notification proxy once
            let proxy = match ashpd::desktop::notification::NotificationProxy::new().await {
                Ok(p) => p,
                Err(e) => {
                    error!("Failed to create notification proxy: {}", e);
                    return;
                }
            };

            let mut notification_counter = 0u32;
            while let Ok(n) = r.recv().await {
                let notification_id = if let Some(id) = n.portal_id.clone() {
                    id
                } else {
                    notification_counter = notification_counter.wrapping_add(1);
                    format!("ntfyr-notification-{notification_counter}")
                };

                // Build portal notification
                let mut portal_notif = ashpd::desktop::notification::Notification::new(&n.title);
                portal_notif = portal_notif.body(n.body.as_str());
                // Report body clicks as ActionInvoked(NOTIFICATION_DEFAULT_ACTION)
                // so the listener can open the stored click URL.
                portal_notif = portal_notif.default_action(NOTIFICATION_DEFAULT_ACTION);

                // Add action buttons
                for a in n.actions.iter() {
                    match a {
                        models::Action::View { label, .. } | models::Action::Http { label, .. } => {
                            let json = serde_json::to_string(a).unwrap();
                            let button = ashpd::desktop::notification::Button::new(label, &json);
                            portal_notif = portal_notif.button(button);
                        }
                        _ => {}
                    }
                }

                // Record this notification's click URL before sending, so an
                // ActionInvoked emitted before we resume sees the new URL.
                // `None` clears a stale URL left by an earlier notification on
                // a reused id. The guard is dropped before the `.await`.
                let prior_click = {
                    let mut map = click_urls
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let prior = map.get(&notification_id).map(str::to_owned);
                    map.set(notification_id.clone(), n.click.clone());
                    prior
                };

                // Send via portal
                if let Err(e) = proxy.add_notification(&notification_id, portal_notif).await {
                    error!("Failed to send notification via portal: {}", e);
                    // Restore the prior entry (removing it if there was none).
                    click_urls
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .set(notification_id.clone(), prior_click);
                } else {
                    ui_tx.send(()).await.ok();
                }
            }
        });
        struct Proxies {
            notification: async_channel::Sender<models::Notification>,
        }
        impl models::NotificationProxy for Proxies {
            fn send(&self, n: models::Notification) -> anyhow::Result<()> {
                self.notification.send_blocking(n)?;
                Ok(())
            }
        }
        impl models::NetworkMonitorProxy for Proxies {
            fn listen(&self) -> Pin<Box<dyn Stream<Item = ()>>> {
                let (tx, rx) = async_channel::bounded(1);
                let prev_available = Rc::new(Cell::new(false));

                gio::NetworkMonitor::default().connect_network_changed(move |_, available| {
                    if available && !prev_available.get() {
                        if let Err(e) = tx.send_blocking(()) {
                            warn!(error = %e);
                        }
                    }
                    prev_available.replace(available);
                });

                Box::pin(rx)
            }
        }
        let proxies = std::sync::Arc::new(Proxies { notification: s });
        let ntfy = ntfy_daemon::start(dbpath.to_str().unwrap(), proxies.clone(), proxies).unwrap();
        self.imp()
            .ntfy
            .set(ntfy)
            .or(Err(anyhow::anyhow!("failed setting ntfy")))
            .unwrap();
        self.imp().hold_guard.set(self.hold()).unwrap();
    }

    fn build_window(&self) {
        let ntfy = self.imp().ntfy.get().unwrap();

        let window = NtfyrWindow::new(self, ntfy.clone());

        let visible = self.imp().tray_visible.clone();
        let app = self.clone();
        window.connect_notify_local(Some("visible"), move |win, _| {
            let is_visible = win.is_visible();
            visible.store(is_visible, Ordering::Relaxed);
            if is_visible {
                app.set_unread(false);
            }
            app.update_tray();
        });
        // Sync initial state
        self.imp()
            .tray_visible
            .store(window.is_visible(), Ordering::Relaxed);

        *self.imp().window.borrow_mut() = window.downgrade();
    }
    fn set_unread(&self, unread: bool) {
        let imp = self.imp();
        if imp.tray_has_unread.load(Ordering::Relaxed) != unread {
            imp.tray_has_unread.store(unread, Ordering::Relaxed);
            self.update_tray();
        }
    }

    fn update_tray(&self) {
        if let Some(handle) = self.imp().tray.get() {
            let handle = handle.clone();
            crate::async_utils::RUNTIME.spawn(async move {
                let _ = handle.update(|_| {}).await;
            });
        }
    }
}

impl Default for NtfyrApplication {
    fn default() -> Self {
        glib::Object::builder()
            .property("application-id", APP_ID)
            .property("flags", gio::ApplicationFlags::HANDLES_COMMAND_LINE)
            .property("resource-base-path", "/io/github/tobagin/Ntfyr/")
            .build()
    }
}

#[cfg(test)]
mod deep_link_tests {
    use super::*;

    #[test]
    fn accepts_case_insensitive_ntfy_schemes() {
        for uri in [
            "ntfy://example.com/topic",
            "NTFY://example.com/topic",
            "NtFy://example.com/topic",
        ] {
            assert!(has_ntfy_scheme(uri));
            assert_eq!(parse_ntfy_deep_link(uri).unwrap().topic, "topic");
        }
        assert!(!has_ntfy_scheme("https://example.com/topic"));
        assert!(!has_ntfy_scheme("ntfy:"));
        assert!(!has_ntfy_scheme("éééé"));
    }

    #[test]
    fn parses_standard_ntfy_links() {
        let link = parse_ntfy_deep_link("ntfy://ntfy.sh/mytopic").unwrap();
        assert_eq!(link.server, "https://ntfy.sh");
        assert_eq!(link.topic, "mytopic");
        assert_eq!(link.display_name, None);

        let link = parse_ntfy_deep_link("ntfy://example.com/mytopic?display=My+Topic").unwrap();
        assert_eq!(link.server, "https://example.com");
        assert_eq!(link.topic, "mytopic");
        assert_eq!(link.display_name.as_deref(), Some("My Topic"));
    }

    #[test]
    fn parses_ports_and_insecure_links() {
        let link = parse_ntfy_deep_link("ntfy://example.com:8443/mytopic").unwrap();
        assert_eq!(link.server, "https://example.com:8443");

        let link = parse_ntfy_deep_link("ntfy://example.com/mytopic?secure=false").unwrap();
        assert_eq!(link.server, "http://example.com");

        let link = parse_ntfy_deep_link("ntfy://example.com:8080/mytopic?secure=false").unwrap();
        assert_eq!(link.server, "http://example.com:8080");
    }

    #[test]
    fn normalizes_server_identity() {
        for (uri, expected) in [
            ("ntfy://EXAMPLE.COM/topic", "https://example.com"),
            ("NTFY://EXAMPLE.COM:443/topic", "https://example.com"),
            ("ntfy://EXAMPLE.COM:8443/topic", "https://example.com:8443"),
            ("ntfy://EXAMPLE.COM:80/topic?secure=false", "http://example.com"),
            ("ntfy://EXAMPLE.COM:8080/topic?secure=false", "http://example.com:8080"),
            ("ntfy://[::1]:8443/topic", "https://[::1]:8443"),
        ] {
            assert_eq!(parse_ntfy_deep_link(uri).unwrap().server, expected);
        }
    }

    #[test]
    fn rejects_invalid_ntfy_links() {
        for value in [
            "https://example.com/mytopic",
            "ntfy:///mytopic",
            "ntfy://example.com",
            "ntfy://example.com/a/b",
            "ntfy://user@example.com/mytopic",
            "ntfy://user:password@example.com/mytopic",
            "ntfy://example.com/bad%2Ftopic",
        ] {
            assert!(
                parse_ntfy_deep_link(value).is_err(),
                "expected {value} to be rejected"
            );
        }
    }
}
