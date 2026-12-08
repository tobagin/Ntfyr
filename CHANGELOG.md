# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.9.1] - 2026-12-08

### 🐛 Fixed

- **Private/reverse-proxied server connections (issue #11)**: Enabled `reqwest`'s `http2` and `system-proxy` features (previously omitted by `default-features = false`) so TLS ALPN negotiates HTTP/2 multiplexing, and removed invalid `Content-Type` / `Transfer-Encoding: chunked` headers from bodyless `GET /<topic>/json` requests.
- **Silent connection hangs**: Added 30-second timeouts for both HTTP response headers and the initial `open` stream event so buffered or stalled reverse proxies surface a clear timeout error instead of hanging indefinitely in `Degraded`.
- **Listener lifecycle and reconnects**: Reconnect with backoff when a server or proxy cleanly closes an idle stream (EOF) instead of permanently exiting the listener; backed `ListenerHandle::state()` with `tokio::sync::watch` so querying state no longer cancels in-flight connections; fixed retry backoff shift overflow after 63 consecutive retries.
- **Account changes & server URLs**: Restart matching server listeners immediately when adding or removing an account, normalize trailing slashes in subpath URL building and credential lookups, and trim whitespace/trailing slashes in the Add Server dialog.

### 🔧 Changed

- **Diagnostics**: Enabled `tracing-subscriber`'s `env-filter` feature so `RUST_LOG` works (defaulting to `info`), and replaced `dbg!(status)` with structured `info!` connection and status logs.

## [0.9.0] - 2026-11-28

### ✨ Added

- **`ntfy://` deep-link support (PR #29 by @simontuckwell)**: Ntfyr now registers as an `x-scheme-handler/ntfy` desktop handler for `ntfy://host/topic` links, including `display=` names, `secure=false`, custom ports, and IPv6 hosts. Opening a link prompts with a confirmation dialog (with an explicit security warning for plain HTTP), respects App Lock, reuses matching existing server identities/accounts, and makes repeated links idempotent.

### 🐛 Fixed

- **Safer topic unsubscribe (issue #30)**: Moved **Unsubscribe** into its own separated section at the bottom of the subscription menu away from **Clear all notifications**, and added a destructive confirmation dialog before unsubscribing to prevent accidental taps.

### 🔧 Changed

- **Dependencies**: Major bumps for `ashpd 0.13→0.14`, `oo7 0.6→0.7`, `rusqlite 0.40→0.43`, and `zbus 5.12→6`, plus `cargo update` across the workspace (`gtk4 0.11.5`, `libadwaita 0.9.2`, `tokio 1.54.1`, `reqwest 0.13.5`, `ureq 3.5.2`, `ksni 0.3.8`, `pulldown-cmark 0.13.6`, and others) and regenerated Flatpak `cargo-sources.json`.

## [0.8.0] - 2026-10-01

### ✨ Added

- **Access token authentication**: Accounts can authenticate with an ntfy access token (HTTP Bearer) instead of a username and password. Pick the method in the account dialog; tokens are kept in the system keyring next to existing password credentials, and old password accounts keep working untouched.

### 🔧 Changed

- **GNOME 51 runtime**: Flatpak builds now target the `org.gnome.Platform`/`org.gnome.Sdk` 51 runtime.
- **Dependencies**: Major bumps for `aes-gcm 0.10→0.11`, `base64 0.22→0.23`, `rusqlite 0.39→0.40`, `sha2 0.10→0.11`, `gettext-rs 0.7→0.8`, and `relm4-macros 0.10→0.11`, plus `cargo update` across the rest of the tree. Dropped reqwest's obsolete `rustls-native-certs` feature.

## [0.7.2] - 2026-08-10

### 🐛 Fixed

- **Unified inbox sort direction (issue #26)**: The unified inbox now honors the `Sort descending` preference from Preferences. Previously the per-topic views were sorted correctly but the unified inbox captured the setting by value at startup and never re-sorted when the toggle changed. The sorter now reads the setting dynamically and is invalidated via `SorterChange::Different`.

### 🔧 Changed

- **Dependencies**: Updated Rust dependencies to latest compatible versions via `cargo update` (`gtk4 0.11.3→0.11.4`, `glib/gio 0.22.6→0.22.8`, `zbus 5.16→5.19`, `ashpd 0.13.11→0.13.13`, `aws-lc-sys 0.41.0→0.44.0`, `rustls 0.23.40→0.23.43`, `tokio 1.52→1.53`, `chrono 0.4.44→0.4.45`, and 150+ others).

## [0.7.1] - 2026-07-01

### 🐛 Fixed

- **Markdown rendering**: Messages published as Markdown are now rendered correctly. ntfy flags these with `content_type: text/markdown`, which the client previously ignored.

## [0.7.0] - 2026-06-30

### ✨ Added

- **Delete single notifications**: Remove individual notifications with a trash button on each message row, in both the per-topic view and the unified inbox.
- **Filter by priority and tags**: Filter rules can now match on an exact priority and required tags in addition to an optional regex pattern; existing regex-only rules keep working.
- **Notification updates**: Honour ntfy's update/clear/delete feature — an updated notification replaces the original instead of appearing as a duplicate, cleared/deleted notifications are removed, and updated messages show an "Edited" badge.
- **Localized READMEs**: German, Spanish, French, Portuguese, and Russian translations of the README, with a language switcher.

## [0.6.2] - 2026-06-14

### 🔒 Security

- **Notification rendering**: Escape markdown link URLs before building Pango markup, closing a markup-injection vector from server-controlled link targets.
- **View actions**: Restrict `view` action URLs to `http`/`https` schemes, preventing server-controlled messages from opening `file:`, `tel:`, and other handler URIs.
- **HTTP actions**: Validate `http` action targets (http(s) only, blocking loopback/private/link-local hosts to limit SSRF) and require explicit user confirmation showing the real request target before sending.
- **App lock**: Compare unlock passwords in constant time, and fail closed (deny unlock) when the keyring cannot be read instead of granting access.
- **Daemon hardening**: Bound SSE per-line buffering to prevent memory exhaustion from a malicious or compromised server, validate the encryption key length before use, and compile filter regexes once per subscription with bounded size limits.
- **Flatpak**: Drop unused system-bus and PolicyKit permissions from the development manifest.

## [0.6.1] - 2026-06-03

### 🔧 Changed

- **Dependencies**: Updated all Rust dependencies to their latest semver-compatible versions (gtk4/glib 0.22.x, ashpd 0.13.11, hyper 1.10.1, rand 0.10.1, clap 4.6.1, and others).

## [0.6.0] - 2026-06-03

### ✨ Added

- **UI language selector (PR #18)**: Choose the interface language in Preferences, independent of the system locale. Changing it prompts for a restart to re-render all strings.
- **New translations**: European Portuguese (pt_PT), Brazilian Portuguese (pt_BR), and British English (en_GB), alongside the existing Russian, German, Spanish, and French. The English entry is split into US (source) and UK variants.

### 🐛 Fixed

- **Missing notification history on first subscription (PR #17)**: New subscriptions now load the server's topic cache (`since=0`) while still marking pre-existing messages as read, so history appears without spamming desktop notifications. A separate `listen_since` cursor keeps cleared notifications from being replayed after reconnect.
- **Window not shown on launcher reactivation (PR #16)**: Launching the app while a background instance is already running now always presents the window; `start-in-background` only suppresses it on first launch.

### 🔧 Changed

- **Packaging (PR #18)**: The custom-LOCALEDIR catalog copy is derived from the installed `.mo` set instead of a hardcoded language list, so future languages are bundled automatically.

## [0.5.4] - 2026-05-10

### 🐛 Fixed

- **Startup crash on missing Secret portal (issue #12)**: The keyring no longer panics when `org.freedesktop.portal.Secret` is unavailable or unusable. It now falls back to the host Secret Service over DBus, and finally to a non-persistent in-memory store, so the app keeps launching.
- **Add account fails with "Password (secret from portal) too short: 0" (issue #14)**: Same fallback path covers the case where the portal returns an unusable master key — account creation retries via Secret Service.
- **Tray icon invisible on dark panels (issue #13)**: Symbolic tray SVGs now use the KDE `ColorScheme-Text` / `ColorScheme-Highlight` idiom and `currentColor`, so the tray icon is themed by the panel on KDE Breeze Dark and other dark themes.
- **Notification replay after Clear (PR #15)**: Clearing notifications now atomically bumps `read_until` and deletes cached messages in a single transaction, so reconnecting no longer replays the server-side topic cache from epoch.
- **Inflated launcher badge counters (PR #15)**: Desktop portal notifications use a stable per-(server, topic) id, so new alerts replace the previous portal notification instead of accumulating shell badge entries.
- **Empty topic clear errored (PR #15)**: `delete_messages` no longer fails when no rows match.

### 🔧 Changed

- **Desktop file `Exec` (PR #15)**: Uses the absolute `@bindir@/ntfyr` path so launchers that drop `~/.local/bin` from `PATH` still start the app.

## [0.5.3] - 2026-03-28

### 🐛 Fixed

- **HTTPS connections to private servers**: Fixed a regression where subscribing to self-hosted ntfy servers via HTTPS would fail with "invalid URL, scheme is not http". Caused by a missing `rustls` feature when updating the `reqwest` dependency from 0.12 to 0.13.

## [0.5.2] - 2026-03-23

### 🐛 Fixed

- **Build**: Removed unused capnproto module from Flatpak manifests (was never a required dependency).

## [0.5.1] - 2026-03-23

### 🐛 Fixed

- **Build**: Fixed Flatpak build failure by updating Cargo.lock and regenerating cargo-sources.json to match declared crate versions.

## [0.5.0] - 2026-03-23

### ✨ New Features

- **Date/Time Format**: Customizable timestamp format for message rows via Preferences (ISO, European, US, time-only, short).

### 🐛 Fixed

- **Window Focus**: Re-activating the app now always brings the window to the foreground (issue #7).
- **Tray Icon**: System tray now shows a full-color icon on KDE dark themes instead of an invisible symbolic icon (issue #9).

### 🔧 Changed

- **Runtime**: Updated Flatpak runtime to GNOME 50.
- **Dependencies**: Updated all Rust crates to latest versions (gtk4 0.11, libadwaita 0.9, ashpd 0.13, rand 0.10, oo7 0.6, rusqlite 0.39, reqwest 0.13, and more).
- **Build**: Build script now uses a shared local Flatpak repo (`~/repo`) to avoid stale build artifacts.

## [0.4.1] - 2026-02-15

### Fixed
- **AppStream**: Fixed metadata validation issues by removing HTML tags from release description.

## [0.4.0] - 2026-02-15

### Added
- **App Lock**: Secure your notifications with an application lock code.
- **Auto-Lock**: Automatically lock the application after a period of inactivity.
- **Privacy Mode**: Hide notification content in system notifications when locked.
- **Secrets Management**: Enhanced security for storing sensitive data using libsecret.

### Changed
- **Settings Redesign**: Reorganized settings into logical sections (General, Appearance, Privacy).
- **Security Check**: Application now verifies security configuration on startup.

## [0.3.0] - 2026-01-25

### Added

- **End-to-End Encryption**: Full support for sending and receiving encrypted messages
  - Automatic decryption of incoming encrypted notifications
  - New "Encrypt Message" toggle in Advanced Message Dialog
  - Encryption keys stored securely in system keyring via libsecret
  - New "Encryption Key" field in Subscription Info dialog

### Changed

- Updated Flatpak manifest with `org.freedesktop.secrets` permission for keyring access

## [0.2.1] - 2026-01-12

### Changed
- Improved metadata validation (summary, description, branding coverage)
- Simplified README and added Flathub/Ko-Fi badges
- Improved build instructions to use `build.sh`

## [0.2.0] - 2026-01-10

### Added

- **Filter Rules**: Added ability to filter notifications based on rules.
- **Filter Dialog**: New dialog to create and manage filter rules.

### Changed

- **Unified Dialogs**: Refactored "Add Server" and "Add Account" dialogs to match the "Add Topic" aesthetic.
- **Server Actions**: Improved server actions menu with `GtkMenuButton` and better styling.
- **UI Polish**: Various visual improvements to dialogs and menus.

### Fixed

- **Muted Icon**: Muted subscriptions now correctly show a muted icon in the topic list.
- **Database Migrations**: Fixed issues with database migrations.


## [0.1.2] - 2026-01-06

### Changed

- **Portal-based Notifications**: Refactored notification system to use XDG Desktop Portal (`ashpd`) instead of direct D-Bus communication with `org.freedesktop.Notifications`. This improves sandboxing and follows Flatpak best practices.

### Removed

- Removed `--talk-name=org.freedesktop.Notifications` D-Bus permission from Flatpak manifests as it's no longer needed with portal-based notifications.

## [0.1.1]

### Fixed

- Fixed flatpak build failure by switching `capnproto` source to official tarball.
- Fixed offline build failure by correctly setting `CARGO_HOME` in `meson.build`.

## [0.1.0] - 2026-01-04

### Added
- **Custom Servers**: Added support for custom ntfy servers in Preferences.
- **Server Grouping**: Subscriptions are now grouped by server in the side panel.
- **Unified Preferences**: Merged default server selection into the main server list.
- **Enhanced About Dialog**: Added credits, links, and legal info.
- **Markdown Support**: Messages now support Markdown rendering.
- **Timezone Conversion**: Message timestamps are converted to local time.
- **Message Sorting**: Added option to sort messages by date.
- **Shortcuts**: Added keyboard shortcuts for Preferences (`Ctrl+,`) and About (`F1`).
- **Autostart**: Implemented reliable background autostart using XDG Portal.
- **Tray Icon**: Enhanced system tray integration with window toggling.
- **Mobile Navigation**: Improved navigation flow on mobile devices.

### Changed
- **UI Improvements**: Polished various UI elements, including tooltips and centered action buttons.
- **Account Dialog**: Refined the "Add Account" dialog and account list.
- **Shortcuts Dialog**: Upgraded to `Adw.ShortcutsDialog` for better UX.
- **Dependencies**: Updated `gettext-rs` and other dependencies for reliable Flatpak builds.

### Fixed
- **Notification Flooding**: Fixed issue where old notifications re-appeared on new subscriptions.
- **Subscription Crash**: Resolved crash when opening "Subscription Info".
- **Libadwaita API**: Fixed compatibility issues with Libadwaita 1.6+.
- **Message Clearing**: Message input now properly clears after sending.
- **Compilation Warnings**: Cleaned up unused code and warnings.

