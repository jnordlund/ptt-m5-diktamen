# Running Bridge on Login (`launchd`)

## 1. Build and install the binary

```bash
cd bridge
cargo build --release
mkdir -p ~/.local/bin
cp target/release/ptt-bridge ~/.local/bin/ptt-bridge
```

## 2. Create configuration

```bash
mkdir -p ~/.config/ptt-m5-diktamen
cp config.example.toml ~/.config/ptt-m5-diktamen/config.toml
# Edit ~/.config/ptt-m5-diktamen/config.toml and set a strong auth_token
```

## 3. Grant macOS Accessibility permission

Open **System Settings → Privacy & Security → Accessibility**, click **+**, and add `~/.local/bin/ptt-bridge`.

If permission is missing, `ptt-bridge` logs a warning at startup pointing to the exact executable path.

## 4. Install and start the LaunchAgent

```bash
sed "s|REPLACE_WITH_USER|$USER|g" launchd/se.jnordlund.ptt-bridge.plist \
  > ~/Library/LaunchAgents/se.jnordlund.ptt-bridge.plist

launchctl bootstrap "gui/$(id -u)" ~/Library/LaunchAgents/se.jnordlund.ptt-bridge.plist
```

Logs are written to `~/Library/Logs/ptt-bridge.log`.

### Restart / Stop

```bash
# Restart after rebuilding ~/.local/bin/ptt-bridge
launchctl kickstart -k "gui/$(id -u)/se.jnordlund.ptt-bridge"

# Unload
launchctl bootout "gui/$(id -u)/se.jnordlund.ptt-bridge"
```
