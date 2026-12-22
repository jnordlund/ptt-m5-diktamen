# ADR-0001: Run the Bridge as a Rust menu bar app instead of a `launchd` agent

- **Status:** Accepted
- **Date:** 2026-12-14
- **Phase:** 3
- **Supersedes:** the "CLI/`launchd` background process, no menu bar GUI" runtime decision in [#4](https://github.com/jnordlund/ptt-m5-diktamen/issues/4) and the Phase 1 & 2 map ([#1](https://github.com/jnordlund/ptt-m5-diktamen/issues/1))

## Context

In Phases 1 and 2 the **Bridge** ships as a single Rust binary in `~/.local/bin`, which a LaunchAgent plist (`se.jnordlund.ptt-bridge`) starts at login. All settings live in `~/.config/ptt-m5-diktamen/config.toml` and are read once at startup. In daily use this means:

- Changing the silence threshold, the model or anything else means editing TOML and running `launchctl kickstart -k`.
- You can't see whether the **Handset** is connected, which model is loaded, or whether Accessibility permission is missing without tailing `~/Library/Logs/ptt-bridge.log`.
- Rebuilding the ad hoc signed binary can invalidate the Accessibility (TCC) grant.
- There is no way to boost quiet speech before transcription.

## Decision

The **Bridge** becomes `PTT Bridge.app`, installed in `/Applications`, running as an `LSUIElement` menu bar app with a **Status Menu**.

1. **Rust only.** The existing `ptt-bridge` crate builds the app executable and draws the menu with `NSStatusItem`/`NSMenu` through `objc2-app-kit`. There is no Swift, Tauri or helper process, so the app still has exactly one process and one TCC Accessibility entry, the property that led to choosing Rust in #4.
2. **AppKit owns the main thread.** The `tokio` runtime (WebSocket, mDNS, Dictation queue) moves to background threads.
3. **`config.toml` stays the single source of truth.** The menu writes changes back with `toml_edit` so comments survive. External edits are hot-reloaded.
4. **Input Gain is software only** and is applied in the Bridge *after* the Silence Gate, so the calibrated `min_rms` keeps measuring the raw microphone level.
5. **Models hot-swap.** A newly selected model loads and warms up in the background, and the old one keeps serving until the swap.
6. **`SMAppService.mainApp` replaces the LaunchAgent** for starting at login.
7. **Stable code signing** with an Apple Development identity and a fixed bundle ID, so the TCC grant survives rebuilds.
8. **A `--headless` mode keeps** today's behaviour for development.

## Considered options

- **SwiftUI `MenuBarExtra` + Rust as a helper or static library.** It would give a nicer settings window, but it means two languages, two build systems, FFI or IPC, and blurred TCC responsibility. Rejected because every planned setting fits in a menu.
- **Tauri / web UI.** Far too heavy for a status menu. Rejected.
- **Keep `launchd` and add a separate menu bar client that talks to it over IPC.** That makes two processes and an IPC protocol to maintain. Rejected.
- **Hardware mic gain on the Handset (`ES8311` PGA) instead of software gain.** It would give better signal-to-noise, but it needs a protocol extension and firmware NVS work. Deferred until after Phase 3.

## Consequences

- `KeepAlive` goes away, so a crashed Bridge is no longer restarted automatically. That is accepted: crashes have been rare, and the menu bar icon makes it obvious when the Bridge is not running.
- The app has to write its own log file, since `launchd` no longer redirects stdout and stderr.
- `bridge/launchd/` is deleted once the app is verified, and the install script removes an existing LaunchAgent.
- `main.rs` has to be restructured (main-thread AppKit loop, background runtime), and `Config` moves from an `Arc<Config>` fixed at startup to a shared, swappable settings value.
- Distribution stays personal: no notarization or DMG. *Changed 2026-12-22: from 0.1.0 the Bridge is also released as a notarized DMG signed with Developer ID (`bridge/scripts/release.sh`).*
