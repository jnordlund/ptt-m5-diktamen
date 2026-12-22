# PTT Bridge.app

The **Bridge** runs as a menu bar app, `/Applications/PTT Bridge.app`, with a
walkie-talkie icon in the **Status Menu**. It starts at login through
`SMAppService` (the "Open at Login" checkbox). There is no Dock icon and
no terminal window.

## Install or update

```bash
cd bridge
scripts/install-app.sh
```

The script:

1. Builds `--release` and assembles `target/release/PTT Bridge.app` from
   `macos/Info.plist` and `macos/AppIcon.icns`.
2. Signs the app with the hardened runtime and checks the result with
   `codesign --verify --deep --strict`.
3. Retires the old LaunchAgent (`se.jnordlund.ptt-bridge`) if it is still
   installed, and quits a running `PTT Bridge.app`.
4. Copies the app to `/Applications` with `ditto` and opens it.

The first launch from `/Applications` turns on start at login. If you later
turn it off in the menu, it stays off.

`scripts/install-app.sh --build-only` builds and signs without installing.

If the copy to `/Applications` fails with "Operation not permitted", allow
your terminal under **System Settings → Privacy & Security → App
Management**, then run the script again.

## Signing

The Accessibility grant belongs to the app's *designated requirement*: its
bundle ID plus the signing certificate. Sign with the same identity every time,
and a rebuild keeps the grant.

The script picks the identity in this order:

1. `PTT_SIGN_IDENTITY`: a name or SHA-1 hash from
   `security find-identity -v -p codesigning`.
2. The first `Apple Development: …` identity in the keychain.
3. Ad hoc (`-`). The script warns that macOS may ask for Accessibility again
   after every build.

An Apple Development certificate is enough for an app you build and run on your
own Mac. To renew or create certificates, use the `asc` CLI
(`asc certificates list`, `asc certificates create`) or Xcode → Settings →
Accounts.

Releases are signed with Developer ID, which gives a different designated
requirement. If you switch between a local build and a released one, macOS
asks for Accessibility again.

## Releasing

`scripts/release.sh` builds a DMG for other Macs, signed with the
`Developer ID Application` certificate.

1. Set `version` in `Cargo.toml`, run `cargo check` to update `Cargo.lock`, and
   merge to `main`.
2. Run `scripts/release.sh` to build and sign the DMG in `target/release-dmg/`.
   Nothing is uploaded.
3. Run `scripts/release.sh --publish` on an up-to-date, clean `main`. It builds
   the DMG again, has Apple notarize it, staples the ticket, and creates the
   GitHub release `v<version>`.

Notarization uses the default App Store Connect API key in `asc`
(`asc auth status`).

Every release holds the same DMG under two names: `PTT_Bridge-<version>.dmg` and
`PTT_Bridge-latest.dmg`. GitHub sends `releases/latest/download/<file>` to the
newest release, so this link never changes:

<https://github.com/jnordlund/ptt-m5-diktamen/releases/latest/download/PTT_Bridge-latest.dmg>

Drafts and pre-releases do not count as the latest release.

## Granting Accessibility (once)

Pasting needs Accessibility. On the first launch, the menu shows "⚠ Grant
Accessibility Access…". Choose it, then turn on **PTT Bridge** under
**System Settings → Privacy & Security → Accessibility**.

If you used the old LaunchAgent, also remove its `ptt-bridge` entry there and
delete `~/.local/bin/ptt-bridge`.

## Start at login

"Open at Login" in the **Status Menu** registers or unregisters the
app with `SMAppService.mainApp`. The checkbox shows only when the app runs
from `/Applications`. If macOS wants your approval, the row reads "Open at
Login: Approve in System Settings…" and opens **Login Items**.

A crashed **Bridge** is not restarted automatically (ADR-0001). Open the app
again, or log out and back in.

## Logs and configuration

- Log: `~/Library/Logs/ptt-bridge.log` ("Show Log…" in the menu).
- Config: `~/.config/ptt-m5-diktamen/config.toml` ("Open config.toml…").

## Development

```bash
cargo run --release              # menu bar app from the terminal
cargo run --release -- --headless  # no menu bar; logs to stderr
```

Quit the installed app first, so the two do not compete for the port.

## Icons

`macos/make-icons.swift` draws the app icon and the menu bar template images.
After editing it, regenerate both with `scripts/make-icons.sh`, which writes
`macos/AppIcon.icns` and `macos/menubar/*.png`.
