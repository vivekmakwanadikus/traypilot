# TrayPilot

Windows 10/11 x64 tray application written in Rust with an Iced desktop interface.
Project version: **0.1.3**. The interface is keyboard-first: Ctrl+1–3 switch pages; on the dashboard,
Ctrl+K or `/` focuses the filter, ↑/↓ pick a row, Enter / Shift+Enter run its actions, Esc clears.
Settings → Appearance picks Light, Dark or Match Windows and one of five accents.
Unit tests: `cargo test` (10 tests).
The earlier powershell-rust executable and installer passed those checks; the TrayPilot rename awaits a rebuild.
Windows runtime and installation verification are still required before release.

## Behavior

- Dashboard with individual Start/Stop controls and process IDs; activity logs and editable settings.
- Closing the window leaves the application in the tray. Double-click the tray icon or use its menu to reopen it.
- Per-user sign-in startup; configurable delay defaults to 15 seconds. MySQL, MariaDB,
  Sophos login, and the PowerShell helper each have an independent startup toggle, initially enabled.
- Database launch and Sophos HTTPS login are implemented in Rust.
- The existing `db.ps1` is bundled without logic changes, including its existing `0xFC` keyboard event.
  It runs as a hidden PowerShell 7 child. This is intentionally not rewritten.
- Failure notifications use Windows message popups. Startup continues with the other enabled components.
- The dashboard tracks each server process it starts. Occupied ports are reported as unmanaged;
  the app does not adopt or stop pre-existing databases. It checks listener PID ownership before sending shutdown.
- Graceful Quit stops the helper and app-owned databases. A failed database shutdown keeps
  the app open; retry after correcting shutdown credentials, or explicitly confirm Force quit.
  Force quit can interrupt writes and should be a last resort.
- Sophos performs one login request. Quit does not issue a Sophos logout.
- Rust background work happens off the UI thread. Operations are serialized, so a network timeout
  or graceful database shutdown can delay processing a subsequent command by up to its timeout.
- One application instance per Windows session. A second launch directs the user to the tray icon.

## Requirements and initial setup

The installer installs the app only, without administrator privileges. It does not install,
initialize, migrate, upgrade, or delete databases. Each computer must provide its own databases.

1. Install PowerShell 7 x64 from [Microsoft's Windows installation instructions](https://learn.microsoft.com/powershell/scripting/install/installing-powershell-on-windows).
   Set its executable path in Settings. The default points to the current user's WindowsApps alias.
2. Obtain the Windows x64 packages for [MySQL Community Server](https://dev.mysql.com/downloads/mysql/)
   and [MariaDB Server](https://mariadb.org/download/), or use your existing Laragon installation.
   Follow the distribution's initialization steps before using this app. Do not initialize a new
   server over an existing data directory.
3. Give the two servers distinct data directories and ports, for example MySQL 3306 and MariaDB 3307.
   In Settings, select each server's `mysqld.exe`, `my.ini`, and `mysqladmin.exe` (or compatible MariaDB admin executable).
   These default to this machine's existing Laragon locations. The configured port is passed explicitly to each server.
4. Configure the database admin user used for graceful shutdown. The password is read from the
   environment variable named in Settings (`MYSQL_ADMIN_PASS` / `MARIADB_ADMIN_PASS` by default).
   Credentials need permission to shut down that server. For a genuinely passwordless local admin,
   leave its password environment variable unset or clear the field. Passwords are not stored in settings or command arguments.
5. In Windows **Edit environment variables for your account**, create `PORTAL_USER` and `PORTAL_PASS`.
   Environment variables are plaintext user settings, matching the existing script's credential storage.
   Sign out and back in after changing them so sign-in processes inherit the new values.
6. Set the Sophos HTTPS portal URL. Self-signed certificates are allowed initially to match the
   existing script; disable this setting when the portal has a trusted certificate.
7. Set startup toggles and save. On normal launches, use Start controls; on sign-in launches
   (`--tray`), enabled components start after the configured delay.

Logs and settings live in the current user's local application data, in the directory returned by
`directories::ProjectDirs` for `powershell-rust` (normally `%LOCALAPPDATA%\powershell-rust\data`).
`app.log` rotates at about 2 MB with one previous file; the dashboard retains 500 session events.
Database console output is kept separately in `mysql.console.log` and `mariadb.console.log`.
Those database diagnostic files are not currently rotated by the app.

## Existing PowerShell startup migration

Do not run both startup managers concurrently. This source creation does **not** disable
`PowerShellScripts-RunAll`, stop the currently running launcher/helper, or change any registry entries.

After the new executable passes runtime checks, quit/stop the old helper and disable the old
Task Scheduler task before enabling the new installed app. Do not kill unrelated PowerShell processes.
Existing database instances can remain running: the new app will report their ports as unmanaged.
To test ownership/shutdown, gracefully stop the old databases yourself first, then start them through this app.

## Development

Requires the Rust MSVC toolchain and Microsoft C++ build tools / Windows SDK.
Run from this project directory, with the command approvals required by your local policy:

```powershell
cargo fmt --all
cargo check --all-targets
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo build --release --bin traypilot
```

Running the executable is a separate action: it registers sign-in startup according to saved settings.
No database is started by a normal launch until a Start button is clicked. A `--tray` launch does run enabled jobs.
Tests exercise XML/CDATA parsing and signed-manifest rejection without launching jobs or contacting the portal.

## Installer

Use NSIS 3 Unicode. The per-user installer targets `%LOCALAPPDATA%\Programs\TrayPilot`,
creates a Start menu entry, and registers in Windows Installed Apps. No administrator access is requested.
After building the release executable, from `installer`:

```powershell
& 'C:\Program Files (x86)\NSIS\makensis.exe' /DVERSION=0.1.2 TrayPilot.nsi
```

If NSIS is not installed, `tools\build-installer.ps1` downloads a portable NSIS 3.13
compiler to the ignored `target\tools` directory, checks its archive integrity,
and packages the existing release executable. It does not install any system-wide tool
or run the resulting installer. This script requires separate command approval.

Output: `target\release\TrayPilot-setup.exe` (application: `traypilot.exe`).
The development folder is still `D:\code\desktop\powershell-rust`.
Settings/log storage, the single-instance guard, and the uninstall registry identifier
retain their original internal names so early local installations can be upgraded.
An upgrade reuses the existing installation location, preserves settings, and replaces the old startup entry.
Uninstall preserves user settings/logs and all database data. Quit the app before uninstalling.
This project does not yet configure Windows Authenticode code signing.

## GitHub Releases and updates

Automatic updates default **on**. Users can disable them, check manually, and install manually.
Checks occur 30 seconds after launch, then every six hours. Downloads require HTTPS;
the manifest requires an Ed25519 signature from a public key embedded at build time, and
the installer must match the signed SHA-256 digest. There is no unsigned update fallback.

The planned public release repository is `vivekmakwanadikus/traypilot`.
GitHub release builds embed the repository name and public update verification key.
Early local development installers were built without that configuration: replace those
once with the GitHub release installer to receive subsequent automatic updates.

Release setup:

1. Create the public GitHub repository and add this project.
2. Run `tools\configure-release-signing.ps1 -Repository vivekmakwanadikus/traypilot` only
   with the necessary publishing approval. It generates a cryptographically random Ed25519 seed,
   keeps a DPAPI-protected backup outside the project in `%LOCALAPPDATA%\TrayPilot-release`,
   and stores it in GitHub Actions secret `UPDATE_SIGNING_KEY`. Subsequent runs reuse that key.
   This backup is tied to the current Windows account/machine; arrange secure recovery before replacing either.
3. Set repository Actions variable `UPDATE_PUBLIC_KEY` to its base64-encoded 32-byte public verification key.
   Never put the private seed in repository files, settings, logs, or chat.
4. For local release builds, set compile-time `POWERSHELL_RUST_REPOSITORY=owner/repository` and
   `POWERSHELL_RUST_UPDATE_KEY` to the same public key. The workflow supplies both automatically.
5. Set `Cargo.toml` version, then publish the matching `vMAJOR.MINOR.PATCH` tag. The supplied workflow
   checks/tests, builds x64 on Windows, produces a per-user NSIS installer, signs the update manifest,
   and publishes all three release assets. Commit `Cargo.lock` for reproducible dependency resolution.

The `release-manifest` utility signs the exact manifest bytes. Release assets are
`TrayPilot-setup.exe`, `update.json`, and `update.json.sig`.

Before applying an update, the app downloads/verifies the installer, remembers which components were
running, and requests graceful shutdown. Shutdown failure postpones the update; it never force-stops
a database automatically. The installer waits for the app to exit, replaces it, and launches `--resume`.
The restarted app restores the pre-update component selection rather than normal sign-in toggles.
An installer failure after launch can require manually opening the app; full transactional rollback is not implemented.

## Verification still required

- Open/close-to-tray, tray menu, startup registration, and error popups on Windows 10 and 11.
- Database launch/readiness, graceful shutdown with real admin credentials, and preservation of unmanaged servers.
- Sophos login against the real portal; no live authentication is performed by unit tests.
- NSIS install/upgrade/uninstall as a non-admin user.
- End-to-end signed update from one published version to the next, including shutdown failure and interrupted installation.
