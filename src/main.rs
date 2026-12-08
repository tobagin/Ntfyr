mod application;
#[rustfmt::skip]
mod config;
mod async_utils;
pub mod error;
mod i18n;
pub mod secrets;
mod subscription;
mod tray;
pub mod widgets;

use gettextrs::gettext;
use gtk::{gio, glib};

use self::application::NtfyrApplication;
use self::config::RESOURCES_FILE;

fn main() -> glib::ExitCode {
    // Initialize logger (respects RUST_LOG, defaults to info)
    let env_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(env_filter).init();

    // Prepare i18n (locale from GSettings, then gettext catalogs)
    i18n::init();

    glib::set_application_name(&gettext("Ntfyr"));

    let res = gio::Resource::load(RESOURCES_FILE).expect("Could not load gresource file");
    gio::resources_register(&res);

    let app = NtfyrApplication::default();
    app.run()
}
