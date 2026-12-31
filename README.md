# Ntfyr

**Languages:** [English](README.md) · [Русский](README.ru.md) · [Deutsch](README.de.md) · [Español](README.es.md) · [Français](README.fr.md) · [Português](README.pt.md)

A native ntfy.sh client for the GNOME Desktop.

<div align="center">

![Ntfyr Application](data/screenshots/main-window.png)

<a href="https://flathub.org/en/apps/io.github.tobagin.Ntfyr"><img src="https://flathub.org/api/badge" height="110" alt="Get it on Flathub"></a>
<a href="https://ko-fi.com/tobagin"><img src="data/kofi_button.png" height="82" alt="Support me on Ko-Fi"></a>

</div>

## 🎉 Version 0.9.1

**Ntfyr 0.9.1** fixes hanging connections to reverse-proxied self-hosted ntfy servers, enables HTTP/2 multiplexing and system proxy support, and hardens listener reconnects and diagnostics.

### ✨ Key Features

- **🚀 Native and Fast**: Built with Rust and GTK4 for a smooth, native experience.
- **📨 Push Notifications**: Instant notifications from ntfy.sh or self-hosted servers.
- **🔐 End-to-End Encryption**: Send and receive encrypted messages securely.
- **🛡️ App Locking**: Protect your messages with a PIN code.
- **🔄 Background Service**: Runs reliably in the background via system portals.
- **📂 Attachments**: View images and download files directly within the app.
- **🧩 Multiple Servers**: Group subscriptions by server for better organizational.
- **🛡️ Privacy Focused**: Full support for self-hosted instances.

### 🆕 What's New in 0.9.1

- **Private server connection fix**: Enabled HTTP/2 ALPN negotiation and system proxy support, removed invalid `Content-Type` / `Transfer-Encoding` headers from `GET` stream requests, and added 30-second timeouts for response headers and initial stream events.
- **More reliable reconnects**: Reconnect cleanly on proxy idle EOF, stop cancelling in-flight connections when reading listener state, and restart listeners immediately after adding or removing account credentials.
- **URL handling & diagnostics**: Normalized trailing slashes for subpath servers and credential lookups, and enabled `RUST_LOG` filtering.

### Also in 0.9.0

- **`ntfy://` deep-link support**: Open standard `ntfy://host/topic` links directly in Ntfyr (including `display=` names, custom ports, and `secure=false` warnings) with confirmation and App Lock protection.
- **Safer unsubscribe**: Separated **Unsubscribe** from **Clear all notifications** in the subscription menu and added a confirmation dialog.
- **Dependency updates**: Updated Rust dependencies, including `ashpd 0.14`, `oo7 0.7`, `rusqlite 0.43`, and `zbus 6`.

### Also in 0.8.0

- **Access token authentication**: Sign in to a server with an ntfy access token instead of a username and password.
- **GNOME 51 runtime**: Flatpak builds now target the GNOME 51 platform.

### Also in 0.7.1

- **Markdown rendering**: Notifications published as Markdown are now rendered (bold, italics, links, code).

### Also in 0.7.0

- **Delete single notifications**: Remove individual notifications with a trash button on each message row, in both the per-topic view and the unified inbox.
- **Filter by priority and tags**: Filter rules can now match on an exact priority and required tags in addition to an optional regex.
- **Notification updates**: Updated notifications replace the original instead of showing duplicates (marked **Edited**); cleared and deleted notifications are removed.
- **More translations**: Added German, Spanish, French, Portuguese, and Russian README pages.

For detailed release notes and version history, see [CHANGELOG.md](CHANGELOG.md).

## Features

### Core Features
- **Native Desktop Integration**: Uses GTK4 and Libadwaita for a perfect GNOME fit.
- **Unified Server Management**: Manage subscriptions from `ntfy.sh` and custom servers in one list.
- **Persistent Connection**: Daemonized backend ensures you never miss a notification.

### User Experience
- **Action Buttons**: Interact with notifications (Open Link, HTTP actions).
- **Shortcuts**: Keyboard shortcuts for quick navigation (`Ctrl+,`, `F1`, `Ctrl+N`).
- **System Tray**: Quick access and unread status indication.
- **Dark Mode**: Fully supports system-wide dark theme preference.

### Privacy & Customization
- **Self-Hosted Support**: Connect to your own ntfy server instances.
- **Local History**: Notifications are cached locally for offline viewing.
- **No Telemetry**: Your data stays on your machine.

## Building from Source

```bash
# Clone the repository
git clone https://github.com/tobagin/Ntfyr.git
cd Ntfyr

# Build and install development version
./build.sh --dev
```

### Native build (without Flatpak)

Ntfyr also builds directly with meson and cargo:

```bash
git clone https://github.com/tobagin/Ntfyr.git
cd Ntfyr
meson setup build --prefix="$HOME/.local" --buildtype=release
meson compile -C build
meson install -C build
```

On Arch Linux the build dependencies are `meson ninja blueprint-compiler
pkgconf gettext gtk4 libadwaita gtksourceview5`. An AUR recipe is provided in
`packaging/aur`.

## Usage

### Basic Usage

Launch Ntfyr from your applications menu or run:
```bash
flatpak run io.github.tobagin.Ntfyr
```

1.  Click the **+** button to add a subscription.
2.  Enter the topic component (e.g., `mytopic`).
3.  (Optional) Select or add a custom server.

### Sending Notifications

You can test Ntfyr using `curl`:

```bash
curl -d "Hello from CLI" ntfy.sh/mytopic
```

### Keyboard Shortcuts

- `Ctrl+,` - Open Preferences
- `Ctrl+Q` - Quit Application
- `F1` - Show Shortcuts Help
- `Ctrl+N` - Subscribe to new topic
- `Ctrl+F` - Search notifications

## Privacy & Security

Ntfyr is designated to respect your privacy:

- **Sandboxed**: Distributed as a Flatpak with strict permissions.
- **Local Data**: All history and configuration is stored locally.
- **Open Source**: Code is fully available for audit.

## Contributing

Contributions are welcome! Please see [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines.

- Reporting Bugs: [GitHub Issues](https://github.com/tobagin/Ntfyr/issues)
- Discussions: [GitHub Discussions](https://github.com/tobagin/Ntfyr/discussions)

## License

Ntfyr is licensed under the [GPL-3.0-or-later](LICENSE).

## Acknowledgments

- **ntfy.sh**: For the amazing notification platform.
- **GNOME**: For the GTK toolkit.
- **Rust**: For the language.

## Screenshots

| Main Window | Topics View | Preferences |
|-------------|-------------|-------------|
| ![Main Window](data/screenshots/main-window.png) | ![Topics](data/screenshots/topics.png) | ![Preferences](data/screenshots/preferences.png) |

---

**Ntfyr** - A native ntfy.sh client for the GNOME Desktop.

