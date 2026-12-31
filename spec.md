# M5Stack StickS3 – Wireless Push-to-Talk (Specification)

> **Status:** Decided and verified (Phase 1 + Phase 2). All technical and UX decisions are locked via [Wayfinder: M5Stack StickS3 Wireless Push-to-Talk (Phase 1 & 2)](https://github.com/jnordlund/ptt-m5-diktamen/issues/1).  
> **Phase 3 (Bridge as a menu bar app):** Specified in [section 9](#9-phase-3--bridge-as-a-menu-bar-app), decision in [ADR-0001](./docs/adr/0001-bridge-as-menu-bar-app.md).  
> **Domain glossary:** See [GLOSSARY.md](./GLOSSARY.md) (**Handset**, **Bridge**, **Dictation Session**, **Chirp**, **Status Menu**, **Input Gain**, **Silence Gate**, **Model**, **Model Swap**, **Vocabulary**, **Pause**).

---

## 1. Overview & Goals
Build a dedicated wireless "walkie-talkie" for Swedish voice dictation (including Swenglish technical terms) between a **Handset** (M5Stack StickS3) and a local **Bridge** on macOS (Apple Silicon).

The user holds `BtnA` on the **Handset** and speaks. The audio is recorded immediately into the device's PSRAM and streamed over Wi-Fi/WebSocket to the **Bridge**. The Bridge transcribes the speech in RAM with the local GGUF model `pianissimo-sv-Q8_0.gguf` on Apple Metal, pastes the text at the cursor without destroying the user's clipboard, and sends the transcript back as a visual receipt on the **Handset** screen.

### Design principles
- **Zero-Loss Start:** Recording into the **Handset**'s `4 MiB` PSRAM ring buffer starts within <50 ms of the button press. The first syllable is never lost, even while Wi-Fi/WebSocket reconnects.
- **Ultra-low latency:** No detour through virtual audio devices. Buffered audio is flushed in a burst over TCP (`TCP_NODELAY`) and transcribed in RAM via `transcribe.cpp` on Apple M5 Metal (~18 ms verified on a warm 0.5 s run).
- **Zero-Config Discovery:** Automatic LAN discovery via Bonjour/mDNS (`_m5ptt._tcp.local.`), with an optional fallback IP in `secrets.h`.
- **Clear physical feedback:** Short walkie-talkie **Chirps**, a live VU meter, a word-wrapped Swedish text receipt (`åäö`) and a cancel function.

### Out of scope (this delivery)
- Phase 3 Smart mode on `BtnB` (LLM clean-up, translation, auto-`Enter`).
- Phase 3 Deep Sleep and `BMI270` IMU *lift-to-wake*.
- English-only dictation modes or a secondary English model.
- A macOS menu bar GUI (a CLI/`launchd` background process was enough). *Specified as Phase 3 in [section 9](#9-phase-3--bridge-as-a-menu-bar-app).*

---

## 2. Hardware & Verified Environment

### Handset: M5Stack StickS3 (SKU `K150`)
| Component | Specification | Verified details |
| :--- | :--- | :--- |
| **SoC** | `ESP32-S3-PICO-1-N8R8` | Dual-core LX7 @ 240 MHz, 8 MB QIO Flash, 8 MB OPI PSRAM |
| **USB-C Serial** | Espressif USB JTAG/serial | Verified port `/dev/cu.usbmodem1101` (`VID:PID=303A:1001`) |
| **Microphone & Codec** | MEMS mic (~65 dB SNR) + `ES8311` | I2C `0x18`, I2S `G14–G18` (**shared half-duplex** between mic & speaker) |
| **Speaker & PA** | 8Ω 1W + `AW8737` | PA controlled via `M5PM1 PYG3`. **Volume cap `<= 178/255` (70 %)** on battery; `M5.Speaker.end()` when idle |
| **Display** | 1.14" IPS LCD (`135 × 240`, `ST7789P3`) | Portrait (`rotation = 0`), driven by `M5GFX@^0.3.1` |
| **Buttons** | `BtnA` (`GPIO 11`, front), `BtnB` (`GPIO 12`, side) | Handled by `M5Unified@^0.3.1` |
| **Battery & PMIC** | 250 mAh LiPo + `M5PM1` (`0x6E`) | Charge status via `M5.Power.isCharging()` / `getBatteryLevel()` |

### Host: MacBook (Apple M5, 24 GB RAM)
- **Installed tools:** `cargo`, `cmake 4.5.1`, `platformio 6.2.0`, Xcode CLI Tools.
- **macOS permissions:** **Accessibility (TCC)** granted to the Bridge (for `CGEventPost` `Cmd+V`); from Phase 3 to `PTT Bridge.app`.

---

## 3. System Architecture

```mermaid
sequenceDiagram
    participant U as User
    participant H as Handset (StickS3: Core 1 Audio/UI, Core 0 Net)
    participant B as Bridge (Rust + transcribe.cpp Metal)
    participant OS as Active window in macOS

    U->>H: Holds BtnA
    H->>H: Start Chirp (35 ms, 880 Hz) -> Speaker.end() -> Mic.begin() (16 kHz)
    H->>B: WS Connect (Authorization: Bearer <token>) + {"type":"start"}
    loop While BtnA is held (max 120 s)
        H->>B: Binary PCM frames (40 ms = 1280 B, burst from 4 MiB PSRAM)
        H->>H: Draws red "ON AIR", timer & live VU meter (~30 FPS)
    end
    U->>H: Releases BtnA
    H->>H: Mic.end() -> Stop Chirp (30 ms, 660 Hz) -> "Transcribing..."
    H->>B: {"type":"stop", "session_id": N}
    B->>B: Length (>=250 ms) & RMS check -> warm pianissimo-sv-Q8_0.gguf (Metal)
    B->>OS: Save NSPasteboard -> write text -> Cmd+V -> 150 ms -> restore NSPasteboard
    B->>H: {"type":"result", "session_id": N, "text": "...", "latency_ms": 85}
    H->>H: Shows green receipt + word-wrapped Swedish text for 4 s
```

---

## 4. Network & Communication Protocol (v1)

### Discovery & Authentication
- **mDNS / Bonjour:** The **Bridge** advertises `_m5ptt._tcp.local.` (default port `8765`, TXT `v=1`). The **Handset** does an mDNS lookup with a `3 s` timeout and falls back to the optional `FALLBACK_BRIDGE_HOST`/`PORT` in `secrets.h` only when mDNS gets no answer. mDNS is re-run after a dropout. During each lookup the Handset keeps its radio fully awake (`WIFI_PS_NONE`, auto light sleep blocked), since the multicast answer is easily missed while the radio dozes. Keep the fallback empty unless the Mac has a fixed address (DHCP reservation): a stale fallback IP only delays reconnection.
- **Wi-Fi provisioning:** 2–3 known Wi-Fi networks (e.g. home + mobile hotspot) are configured in the gitignored `firmware/include/secrets.h`.
- **LAN authentication:** The **Handset** sends a shared secret token as the HTTP header `Authorization: Bearer <token>` on the WebSocket upgrade (`webSocket.setExtraHeaders(...)`). The **Bridge** (`tokio-tungstenite::accept_hdr_async`) compares it in constant time and rejects a wrong or missing token with HTTP `401 Unauthorized` before the upgrade. No local TLS.

### Framing, Keepalive & Buffer Limits
- **Audio format (binary frames):** Raw `16 000 Hz`, `16-bit signed LE`, mono PCM.
  - Chunk size: **`40 ms` (`640 samples` = `1280 bytes`)** per binary WebSocket frame with `TCP_NODELAY` (plus any remainder at `stop`).
- **Keepalive:** WebSocket Ping/Pong every `45 s` (`3 s` timeout, 2 misses → reconnect). Every ping wakes the radio from Modem Sleep, so the interval is kept sparse.
- **Light sleep (battery only):** The firmware is built with `CONFIG_PM_ENABLE` + `CONFIG_FREERTOS_USE_TICKLESS_IDLE` (pioarduino `custom_sdkconfig`). The PM locks are released when the screen is off, no audio is active, no session is running and there is no USB-C voltage (M5PM1 VBUS < 4 V). The CPU then scales down to 40 MHz and the chip auto light-sleeps between Wi-Fi beacons. Any VBUS (computer or charger) keeps the chip awake, so USB Serial/JTAG can always flash and log. Measured: ~54 % of battery time in light sleep (~7,400 sleep periods in ~200 s), with dictation from sleep unchanged.
- **Deep sleep (battery only):** After `20 min` without a button press, under the same idle rules as light sleep (screen off, no audio, quiescent session, no VBUS), the Handset saves the last AP (index into `secrets.h`, channel, BSSID) and the last **Bridge** address to RTC memory, turns Wi-Fi off, holds the backlight pin low and enters deep sleep. Only BtnA/BtnB (GPIO11/12, ext1 any-low) can wake it; the timer wakeup that auto light sleep leaves armed is cleared first. A press boots the Handset (~0.4 s), rejoins the AP directly (measured `1.25–1.4 s`) and reconnects to the Bridge without mDNS: Ready about `2 s` after the press. The press that wakes the Handset only wakes it (a BtnB wake never sends Enter); the next BtnA press records. The PM1 5 V boost (Grove/HAT port) and the IMU are left off at boot, and the ES8311 codec is fully powered down after every Chirp. Just before deep sleep the Handset also switches off the PM1's L3B rail (PM1 GPIO2: LCD panel and backlight, ES8311 codec/mic, speaker amp) and enables the PM1's own I2C idle sleep (I2C_CFG `0x09` = 1 s). M5GFX turns both back on at the next boot; wake-up time is unchanged.
- **PSRAM buffer & burst catch-up:** A `4 MiB` circular ring buffer in PSRAM (~131 s capacity). If the **Handset** starts recording while the WebSocket reconnects, Core 1 buffers from millisecond 0. When `hello` arrives, Core 0 sends `start` and flushes the buffered `40 ms` frames in a tight burst.
- **Maximum length per Dictation Session:** The **Handset** stops at `120 s`, sends `stop` and plays a double **Chirp**. At 32,000 bytes/s, a full session uses 3,840,000 bytes and leaves 354,304 bytes (346 KiB) free in the 4 MiB buffer. The **Bridge** defaults to `max_duration_s = 120` and discards PCM beyond the configured limit. An explicit value in `config.toml` takes precedence.
- **Reconnect:** The Handset retains one full Dictation Session in PSRAM until a terminal reply or cancellation. Streaming advances a cursor. A disconnect resets the cursor, keeps capture running if still held, and drops any queued Enter. The next ready connection gets a fresh `start`, all PCM from byte zero and `stop`. A new recording cannot overwrite a pending one.
- **Automatic retry window:** A retry may start up to `10 s` after release or automatic stop. An upload or transcription already in progress can finish normally. After the window, the Handset holds the audio for confirmation. Deep sleep is inhibited while audio is pending. Power loss or reboot loses the buffer.
- **Lost reply:** The Bridge advertises a random `bridge_id` for the lifetime of its worker. The Handset includes a random per-boot `boot_id` in `stop` when the Bridge supports it. The serial worker keeps only the last reply in RAM, keyed by `(boot_id, session_id)`, so replaying the pending session returns that reply without a second paste. If the Bridge has restarted or does not advertise an ID, a lost reply requires a manual check before resending. Both fields are optional v1 extensions.

### JSON messages (text frames)
- **Bridge → Handset:**
  - `{"type":"hello","v":1,"bridge_id":1234,"model":"pianissimo-sv-Q8_0","ready":true}`
  - `{"type":"result","session_id":42,"text":"Hej världen.","latency_ms":85}`
  - `{"type":"empty","session_id":42,"reason":"silence"|"too_short"|"blank"}`
  - `{"type":"error","session_id":42,"code":"...","message":"..."}` *(`session_id` optional for connection errors)*
- **Handset → Bridge:**
  - `{"type":"start","session_id":42,"sample_rate":16000,"battery_pct":84}`
  - `{"type":"stop","session_id":42,"boot_id":5678}`
  - `{"type":"cancel","session_id":42}`
  - `{"type":"enter"}` *(the **Bridge** sends a `Return` keystroke to the active window)*

---

## 5. Handset Firmware Specification (`firmware/`)

### Toolchain & `platformio.ini` (verified)
- **Platform:** `pioarduino/platform-espressif32` (Arduino Core 3.x / ESP-IDF 5.x) with `board = esp32-s3-devkitc-1`, `board_upload.flash_size = 8MB`, `board_build.arduino.partitions = default_8MB.csv`, `board_build.arduino.memory_type = qio_opi`.
- **Flags:** `-DBOARD_HAS_PSRAM -DARDUINO_USB_MODE=1 -DARDUINO_USB_CDC_ON_BOOT=1` *(not `-mfix-esp32-psram-cache-issue`)*.
- **Libraries:** `m5stack/M5Unified@^0.3.1`, `m5stack/M5GFX@^0.3.1`, `links2004/WebSockets@^2.6.1`.

### Dual-Core Architecture & ES8311 Half-Duplex
- **Core 1 (Audio & UI):** Runs `M5.update()`, LCD rendering (~30 FPS), half-duplex speaker/mic switching, and `M5.Mic.record(..., 16000)` in `20 ms` steps (`320 samples`) straight into the PSRAM ring buffer.
- **Core 0 (Network):** Owns Wi-Fi, mDNS and `WebSocketsClient` (not thread-safe: both `loop()` and `sendBIN()` run exclusively on Core 0). Reads `1280 B` frames from the ring buffer without consuming them.
- **Strict half-duplex:** Always drain `isRecording()`/`isPlaying()` and call `M5.Speaker.end()` before `M5.Mic.begin()`, and vice versa. Leave `M5.Speaker.end()` in effect when idle, so the `AW8737` PA (via `M5PM1 PYG3`) is off.

### Screen UX (`135 × 240`, portrait `rotation = 0`)
- **Fixed top bar (~24 px):** Connection dot (green = ready, yellow = connecting, red = offline), mute icon (when muted), battery percentage (red `< 15 %`) + charging icon on USB-C.
- **6 main modes:**
  1. **Idle:** `READY` / `CONNECTING...`. After any activity (a press, a wake, the end of a session) the backlight stays at full brightness for `5 s`, is then dimmed (brightness `25` of `255`, full is `160`) until `30 s` and then turns off (also on USB-C).
  2. **ON AIR:** Red frame + `ON AIR`, timer (`00:04 / 120s`), live **VU meter** (~30 FPS) + a yellow `BUFFERING` badge while Wi-Fi reconnects.
  3. **Transcribing:** `"Transcribing..."`.
  4. **Result:** Green check + `latency_ms` + word-wrapped Swedish text (`M5GFX` UTF-8 font with `åäö`, cut with `...` after ~5–6 lines) for `4 s`.
  5. **Empty / Cancelled / Error:** `"Silence"`, `"Cancelled"` or a Bridge error for `1.5–2 s`.
  6. **SAVED:** Shows `Waiting for Mac` while offline. The screen may sleep and lights up on reconnect with `Ready to send` or `Check Mac first` if the paste outcome is uncertain.

### Chirps & Button Map
- **Volume:** `140/255` (~55 %, safely below the battery cap `178/255` = 70 %).
  - **Start Chirp:** `35 ms` @ `880 Hz` → `Speaker.end()` → `Mic.begin()` (<50 ms total switch).
  - **Stop Chirp:** `30 ms` @ `660 Hz` right after `Mic.end()`.
  - **Cancel Chirp:** Falling two-tone (`660 Hz` `35 ms` → `440 Hz` `45 ms`).
  - **Error / 120 s cap:** Double beep @ `520 Hz`.
- **Buttons:**
  - **Hold `BtnA`:** Push-to-talk (**Dictation Session**).
  - **Press `BtnB` *while* recording:** **Cancel (`cancel`)**: discards the buffer, sends `cancel`, plays the Cancel **Chirp**, shows `"Cancelled"` and ignores `BtnA` until it is released.
  - **While SAVED:** If the display is off, either button wakes it first. Press `BtnA` when connected to send the buffered session, or `BtnB` to discard without sending Enter. `BtnB` can also discard while waiting offline during the automatic retry window.
  - **Double-click `BtnB` when idle:** Toggle **Chirp** sound on/muted (stored in NVS/`Preferences`).
  - **Single-click `BtnB` with the screen off:** Wake the screen (same full/dimmed/off schedule as above) to check battery and **Bridge** status (does **not** send `enter`).
  - **Single-click `BtnB` with the screen on, full or dimmed (outside capture and buffered recovery):** Send `{"type":"enter"}` to the **Bridge** to confirm/submit the typed text with `Return`.

---

## 6. Bridge Specification (`bridge/`)

### Tech stack (Rust)
- **Language:** **Rust** (a single native Mach-O binary, `ptt-bridge`, packaged as `PTT Bridge.app` with its own macOS Accessibility TCC entry; see §9).
- **Inference:** `transcribe-cpp = { version = "0.6", features = ["metal"] }` (`handy-computer/transcribe.cpp` on Apple Metal).
- **WebSocket & async:** `tokio` + `tokio-tungstenite`.
- **mDNS:** `mdns-sd` (or `dns-sd-native`) for `_m5ptt._tcp.local.`.
- **macOS paste & clipboard:** `objc2-app-kit` + `objc2-foundation` (`NSPasteboard`) and `core-graphics` (`CGEventPost(HID)` + `AXIsProcessTrusted` at start).

### Transcription, Filters & Concurrency
- **Model:** `/Users/jnordlund/Library/Application Support/com.pais.handy/models/pianissimo-sv-Q8_0.gguf` is loaded once at start (`Model::load`), warmed up with `0.5 s` of silence, and run with `RunOptions { language: Some("sv".into()), .. }`.
- **Silence & short-clip filters:** Reject clips shorter than `min_duration_ms = 250` (`too_short`) or below the normalized RMS threshold `min_rms = 0.04` (`silence`, calibrated against the physical StickS3's MEMS mic). Never touch the clipboard if the model returns empty text or whitespace (`blank`).
- **Concurrency:** One active **Handset** connection at a time (a new valid connection replaces a stale one). The **Handset** accepts one pending **Dictation Session** at a time. The **Bridge** serializes transcription and paste so a retry waits for any in-flight session to finish.

### Clipboard-preserving paste (`Cmd+V`) & `Return`
1. Read and save every `NSPasteboardItem` (all UTI types and raw `NSData`, so images, rich text and files are preserved).
2. Write the transcript as UTF-8 (`trailing_space = false` by default, configurable).
3. Send `Cmd+V` (keycode `0x09` + Command flag) via `CGEventPost(HID)`.
4. Wait `restore_delay_ms = 150` (configurable) and restore the original `NSPasteboard`.
5. On `{"type":"enter"}` from the **Handset**, send a plain `Return` keystroke (keycode `0x24`, no modifiers) via `CGEventPost(HID)` without touching `NSPasteboard`. It is serialized after any **Dictation Sessions** in the work queue, so pasting always finishes before `Return`.

### Configuration & operation
- Default path: `~/.config/ptt-m5-diktamen/config.toml` (overridable with `--config <path>`).
- Runs as `/Applications/PTT Bridge.app`, starts at login via `SMAppService`, and logs to `~/Library/Logs/ptt-bridge.log` (see §9 and `bridge/macos/README.md`). It replaces the earlier `launchd` template.

---

## 7. Project Structure

```text
ptt-m5-diktamen/
├── AGENTS.md
├── GLOSSARY.md
├── README.md
├── spec.md                  # This specification
├── docs/agents/             # Issue tracker, triage labels & domain docs
├── docs/adr/                # Architecture decisions (ADR-0001: Bridge as a menu bar app)
├── docs/images/             # README images
├── bridge/                  # Rust project (ptt-bridge)
│   ├── Cargo.toml
│   ├── config.example.toml
│   ├── macos/
│   │   ├── Info.plist       # Bundle ID se.jnordlund.ptt-bridge, LSUIElement
│   │   ├── AppIcon.icns     # App icon (walkie-talkie)
│   │   ├── menubar/         # Menu bar template images, one per state
│   │   ├── make-icons.swift # Draws the app icon and the menu bar icons
│   │   └── README.md        # Install, signing, Accessibility, dev mode
│   ├── scripts/
│   │   ├── install-app.sh   # Build, sign, install to /Applications, retire the LaunchAgent
│   │   └── make-icons.sh    # Generate AppIcon.icns and menubar/*.png
│   ├── src/
│   │   ├── main.rs          # CLI (--headless), logging & startup
│   │   ├── app.rs           # The menu bar app: AppKit, Status Menu, start at login
│   │   ├── status.rs        # Status Menu model (pure, testable) & BridgeEvent
│   │   ├── service.rs       # Start/pause/shut down the Bridge
│   │   ├── settings.rs      # config.toml: read, write back (toml_edit), watch
│   │   ├── config.rs        # Config types & validation
│   │   ├── ws.rs            # tokio-tungstenite WS + Bearer auth
│   │   ├── mdns.rs          # _m5ptt._tcp advertising
│   │   ├── protocol.rs      # v1 JSON messages & validation
│   │   ├── session.rs       # Dictation Session queue: filters, Input Gain, transcription
│   │   ├── gain.rs          # Input Gain
│   │   ├── languages.rs     # English names for language codes
│   │   ├── model.rs         # Model listing & Model Swap
│   │   ├── transcriber.rs   # transcribe-cpp (Metal), loading & warm-up
│   │   ├── paster.rs        # Multi-type NSPasteboard save/restore + CGEvent Cmd+V
│   │   └── logging.rs       # Rotating log file
│   └── tests/
└── firmware/                # PlatformIO project (M5Stack StickS3)
    ├── platformio.ini       # pioarduino + M5Unified@^0.3.1 + WebSockets@^2.6.1
    ├── include/
    │   ├── config.h         # Constants, UX timings & buffer size
    │   └── secrets.example.h # Template for the Wi-Fi list, token & fallback IP
    └── src/
        ├── main.cpp         # State machine, BtnA/BtnB & FreeRTOS tasks
        ├── audio.cpp        # ES8311 half-duplex, Chirps & 4 MiB PSRAM ring buffer
        ├── net.cpp          # Core 0: Wi-Fi, mDNS, WebSocket & burst flush
        └── ui.cpp           # 135x240 portrait UI: top bar, ON AIR, VU, åäö preview
```

---

## 8. Verified Calibration Values (Handset + Bridge)
Measured empirically on a physical M5Stack StickS3 (**Handset**, `ES8311` + `M5Unified@0.3.1` with the default `ADC_VOLUME=0xFF`, `magnification=16`) in an ordinary room:
- **MEMS microphone RMS (`min_rms = 0.04`):**
  - Quiet room (no speech, 2–3 s): `RMS ≈ 0.026 – 0.034` → rejected right away as `empty` (`silence` / `"Silence"`) without Metal inference.
  - Quiet Swedish speech (~15–30 cm): `RMS ≈ 0.160` (~4× above the threshold).
  - Normal Swedish speech: `RMS ≈ 0.231` (~5.8× above the threshold).
  - Close to the mouth (normal voice): `RMS ≈ 0.131 – 0.176`.
  - Normal speech at arm's length (~40–50 cm, 1.2–1.9 s): `RMS ≈ 0.050 – 0.063`. The earlier threshold `0.06` rejected 4 of 6 such clips as `"Silence"`; `0.04` lets all of them through and is still above the room noise. RMS is computed over the whole clip, so pauses and silence before or after the speech lower the value.
  - The live **VU meter** range is calibrated to `-28 dBFS .. -4 dBFS`, so room noise (`<= 0.034`) shows `0` segments and quiet or normal speech shows a clear reading.
- **Wi-Fi Modem Sleep (`WIFI_PS_MIN_MODEM`):**
  - Turns on automatically after `kWifiModemSleepGraceMs = 2000 ms` of stable `Idle` (connected **Bridge** with no pending control messages) and puts Core 0 on `kWifiModemSleepIdleTickMs = 10 ms` idle ticks.
  - Wakes immediately back to `WIFI_PS_NONE` before a Wi-Fi reconnect and on a `BtnA` press (`<= 10 ms` wake time on Core 0; Start **Chirp** + `M5.Mic.begin()` measured at `61–69 ms` in total, including the 35 ms Start **Chirp**, with 0 lost first syllables thanks to PSRAM buffering).
  - Battery operation (250 mAh LiPo) with `140/255` **Chirps** verified without brownout resets.

---

## 9. Phase 3 – Bridge as a menu bar app

> **Status:** Implemented (#20, slices #21–#26). The decision to replace the `launchd` service with a menu bar app is documented in [ADR-0001](./docs/adr/0001-bridge-as-menu-bar-app.md).

### Goal
The **Bridge** runs as a small menu bar app, `PTT Bridge.app`, installed in `/Applications`. It replaces the LaunchAgent plist. The app shows status and lets the user change the most common settings without editing `config.toml` or restarting, including **Input Gain**, sensitivity and the transcription **Model**.

### Architecture (Rust only)
- **One process, one binary:** the same Rust crate (`ptt-bridge`) is built into `PTT Bridge.app/Contents/MacOS/ptt-bridge`. No Swift, no Tauri, no helper process. The app therefore gets its own Accessibility entry in TCC.
- **Threading:** AppKit owns the main thread (`NSApplication` with `NSApplicationActivationPolicy::Accessory`). The `tokio` runtime with WebSocket, mDNS and the dictation queue runs on background threads. Status is sent from the runtime to the UI over a channel and handled on the main thread. Changes from the menu go back through the same settings store.
- **Menu bar:** `NSStatusItem` + `NSMenu` via `objc2-app-kit`. No settings window; anything that does not fit in the menu is edited in `config.toml` via "Open config.toml…".
- **Headless mode stays:** `ptt-bridge --headless` runs the Bridge without the menu bar, as before. It is used for development and debugging (`cargo run -- --headless`).
- **Bundle:** `CFBundleIdentifier = se.jnordlund.ptt-bridge`, `LSUIElement = true` (no Dock icon), `LSMinimumSystemVersion = 13.0`.

### The **Status Menu**
The menu bar icon is a walkie-talkie (the same motif as the app icon) that shows the state: *ready*, *Dictation Session running* (radio waves), *loading model* (hourglass), *paused* (pause) and *needs attention* (exclamation mark; missing Accessibility permission, or a model that failed to load). While no **Handset** is connected (asleep or out of range), the *ready* icon is shown dimmed, using the standard menu bar "inactive" look; the badged states are never dimmed. The **Bridge** drops a Handset that has sent nothing, not even its 45 s heartbeat ping, for 120 s, so a Handset whose battery died or that left Wi-Fi range does not keep the icon at full strength.

```text
● Handset connected · 192.168.1.42 · 🔋 78%
  Model: pianissimo-sv-Q8_0 · last 212 ms
─────────────────────────────
  Input Gain              ▸  Off · +6 dB · +12 dB · +18 dB · Auto
  Sensitivity             ▸  Low · Normal · High
  Model                   ▸  ✓ pianissimo-sv-Q8_0
                             kb-whisper-small-q5_0
                             kb-whisper-medium-q5_0
                             kb-whisper-large-q5_0
                             ──────
                             Choose File…
  Language                ▸  ✓ Swedish · English · Auto-Detect · More Languages ▸
  Trailing Space             (checkbox)
  Vocabulary: 12 terms…      (opens config.toml)
─────────────────────────────
  Pause Dictation            (checkbox)
  Open at Login              (checkbox)
─────────────────────────────
  Copy Auth Token
  Open config.toml…
  Show Log…
  Restart Bridge
  Quit PTT Bridge
```

- **Status rows (display only):** whether the **Handset** is connected or disconnected, the Handset's IP, the latest battery percentage (from `start.battery_pct`), the loaded model and the latest transcription latency.
- **Missing Accessibility permission:** "⚠ Grant Accessibility Access…" is shown at the top. The item calls `AXIsProcessTrustedWithOptions` with a prompt and opens the right pane in System Settings. The permission is checked again periodically until it is granted.

### Settings

| Menu | `config.toml` key | Values | Default | Applies |
|---|---|---|---|---|
| Input Gain | `input_gain` | `"off"`, `"+6db"`, `"+12db"`, `"+18db"`, `"auto"` | `"off"` | Next **Dictation Session** |
| Sensitivity | `min_rms` | Low `0.06` · Normal `0.04` · High `0.035` (another value in the file shows as "Custom (x)") | `0.04` | Next **Dictation Session** |
| Model | `model_path` | `.gguf`/`.bin` in the model folder, or any file | Pianissimo | After loading (**Model Swap**) |
| Language | `language` | The serving model's languages (ISO codes such as `"sv"`), or `"auto"` | `"sv"` | Next **Dictation Session** |
| Trailing Space | `trailing_space` | `true`/`false` | `false` | Next **Dictation Session** |
| Vocabulary | `vocabulary` | List of custom terms, edited in `config.toml` | `[]` | Next **Dictation Session** |
| Pause Dictation | *(not saved)* | – | off | Immediately |
| Open at Login | *(`SMAppService`)* | – | on after install | Immediately |

The network settings `bind_addr`, `port` and `auth_token` are edited only in `config.toml` and take effect after "Restart Bridge".

### **Input Gain** (software amplification)
- The gain is applied in the **Bridge**, on `f32` PCM, **after** the **Silence Gate** and **before** transcription. The silence filter (`min_rms`) therefore always measures the unamplified microphone level, so the calibration in [section 8](#8-verified-calibration-values-handset--bridge) holds regardless of gain. Raising the gain never lets room noise through as speech; sensitivity controls that.
- Fixed steps: `+6 dB` (×2), `+12 dB` (×4) and `+18 dB` (×8). Samples are hard-clipped to `[-1.0, 1.0]`.
- **Auto:** peak-normalizes the whole clip to `-1 dBFS`, capped at `+24 dB` and never below `0 dB` (Auto never attenuates).
- The **Handset** is not affected: the VU meter and the analog mic gain in the `ES8311` are unchanged. Real mic gain on the Handset (a protocol addition and NVS) is a later extension and not part of Phase 3.

### Model choice & Model Swap
- **Listing:** the menu lists `*.gguf` and `*.bin` in the folder of the current `model_path` (default `~/Library/Application Support/com.pais.handy/models/`), sorted by name. "Choose File…" opens an `NSOpenPanel`.
- **Formats:** `transcribe-cpp` 0.6 reads GGUF and whisper.cpp `.bin` and detects the format from the file header. Both `pianissimo-sv-Q8_0.gguf` (Parakeet) and `kb-whisper-*-q5_0.bin` (Whisper) therefore work.
- **Model Swap:** the new model is loaded and warmed up (`0.5 s` of silence) on a background thread while the old one keeps serving **Dictation Sessions**. When the new one is ready, it is swapped in atomically between two sessions and the old one is released. On failure the old model is kept, the menu shows the error, and `model_path` is not written.
- **No model at start:** if the configured model cannot be loaded (for example on a new Mac), the menu shows the error and the Bridge waits. Choosing a model in the menu, or changing `model_path` in `config.toml`, starts it without a restart. A model chosen in the menu is saved to `model_path` only once it has loaded.
- The **Handset** does not need to be told. The model name in the next `hello` (on reconnect) reflects the new model.

### Language
- The Language submenu follows the serving **Model**: after each load the Bridge reads `model.capabilities()`, which reports the model's languages and whether it can detect the language itself.
- Swedish and English come first if the model supports them, then Auto-Detect if the model detects languages, then the rest under "More Languages ▸", sorted by their English names. With Pianissimo (Swedish only, no detection) the submenu is just "Swedish"; with KB-Whisper it lists 99 languages.
- A configured `language` the model does not support stays in `config.toml`. The menu shows it checked and disabled, e.g. "English (not supported by pianissimo-sv-Q8_0)", and the model gets no language hint, so it uses its own default. The same applies to `auto` with a model that cannot detect languages.
- Until a model has loaded, or if it does not report its languages, the submenu shows Swedish and Auto-Detect.

### Vocabulary (custom terms)
- `vocabulary = ["Klang", "StickS3", …]` is passed as `RunOptions::vocabulary`, in priority order.
- Support depends on the model: the Bridge asks `model.supports(Feature::Vocabulary)` after every Model Swap. Without support the menu row reads "Vocabulary: not supported by <model>" (disabled) and the list is not passed, so transcribe.cpp does not log warnings.

### Pause Dictation
While dictation is paused, the **Bridge** closes its WebSocket listener and unregisters the mDNS service. The **Handset** then shows *offline* (red dot) through its existing behaviour, so no protocol change is needed. When the pause is lifted, the listener opens and mDNS advertising starts again.

### Configuration & persistence
- `~/.config/ptt-m5-diktamen/config.toml` is still the single source of truth. Changes from the menu are written back with `toml_edit`, so the user's comments and ordering are kept.
- The Bridge watches the file and reloads when it changes from outside. Invalid TOML is logged and shown in the menu, and the last valid configuration stays in effect.
- If the file is missing at first start, it is created from defaults with a random `auth_token`. The menu shows "Copy Auth Token" so the token can be transferred to the Handset's `secrets.h`.

### Logging
Without `launchd` there is no stdout redirection, so the app writes the `tracing` log to `~/Library/Logs/ptt-bridge.log` itself (the same path as before). The file is rotated at `10 MB`, keeping one previous file. "Show Log…" opens the file in Console.app.

### Installation, signing & start at login
- **Installation:** `bridge/scripts/install-app.sh` builds `--release`, assembles `PTT Bridge.app` from `bridge/macos/Info.plist` and the icon, signs it, copies it to `/Applications` with `ditto`, stops and removes the old LaunchAgent (`launchctl bootout` + delete the plist) and starts the app. The first launch from `/Applications` turns on start at login; if it is turned off in the menu, it stays off.
- **Signing:** with a fixed identity (`PTT_SIGN_IDENTITY`, e.g. `Apple Development: …`) and a stable bundle ID. The Accessibility permission is then tied to the app's designated requirement and survives rebuilds. Ad hoc signing (`-`) is allowed, but the script warns that the permission may have to be granted again after every build.
- **Releases:** `bridge/scripts/release.sh` builds a DMG signed with Developer ID. With `--publish` it is also notarized and published as a GitHub release, under both a versioned name and the fixed name `PTT_Bridge-latest.dmg` (see `bridge/macos/README.md`).
- **Start at login:** `SMAppService.mainApp` (`register`/`unregister`) replaces the `launchd` plist. The checkbox in the menu reflects `SMAppService.status` and is shown only when the app runs from `/Applications`. When macOS requires approval, the row reads "Open at Login: Approve in System Settings…" and opens Login Items. Since `KeepAlive` is gone, a crashed Bridge is not restarted automatically. That is accepted (see ADR-0001).
- `bridge/launchd/` was removed once the app was verified. Headless mode can still be run from the terminal.

### Outside Phase 3 (the Bridge app)
- Real mic gain on the Handset (`ES8311` PGA) and **Chirp** volume set from the Bridge.
- A settings window (SwiftUI or AppKit); everything fits in the **Status Menu** and `config.toml`.
- Smart mode, Deep Sleep and IMU wake (still separate Phase 3 tracks).
