# M5Stack StickS3 (K150) Toolchain, M5Unified ES8311/M5PM1 Audio, and WebSocket Research

> **Ticket**: Wayfinder research ticket #3 (`jnordlund/ptt-m5-diktamen#3`)
> **Scope**: Primary-source verification of the build toolchain, `M5Unified`/`M5GFX` configuration, `ES8311`/`M5PM1`/`AW8737` half-duplex audio switching, and WebSocket streaming client for the **Handset** (M5Stack StickS3, SKU `K150`, `ESP32-S3-PICO-1-N8R8`).

---

## 1. Build Toolchain Selection

| Toolchain | Arduino / IDF Base | StickS3 (`ESP32-S3-PICO-1-N8R8`) Support | Verdict |
| :--- | :--- | :--- | :--- |
| **PlatformIO + `pioarduino/platform-espressif32`** | Arduino Core 3.x / ESP-IDF 5.x | Full support via `board = esp32-s3-devkitc-1` + `qio_opi` (8 MB Flash / 8 MB OPI PSRAM) + `M5Unified` runtime detection (`board_M5StickS3`) | **Recommended** |
| Standard PlatformIO `platformio/platform-espressif32` (`6.12.0`) | Arduino Core 2.0.17 / ESP-IDF 4.4.7 | Works for basic sketches (shown in M5Stack's legacy PlatformIO snippet), but frozen on EOL Core 2.x / IDF 4.4.x | **Avoid** for new firmware |
| `arduino-cli` + M5Stack Board Manager (`>= 3.2.5`) | Arduino Core 3.x / ESP-IDF 5.x | Native `M5StickS3` board target via `package_m5stack_index.json` | Good reference / fallback, weaker dependency pinning than PlatformIO |
| Pure ESP-IDF (`idf.py` / `framework = espidf`) | ESP-IDF 5.x | Supported (`M5Unified` compiles as an IDF component), gives native `esp_websocket_client` | Higher CMake/menuconfig overhead for display/button/PMIC bring-up |

### Why `pioarduino/platform-espressif32` Wins
1. **Matches M5Stack's official Core 3.x target**: M5Stack's official Arduino Board Manager package for StickS3 (`>= 3.2.5` from `https://static-cdn.m5stack.com/resource/arduino/package_m5stack_index.json`) is built on **Arduino-ESP32 3.x (ESP-IDF 5.x)**. Standard PlatformIO `espressif32@6.12.0` is stuck on Arduino-ESP32 2.0.17 (ESP-IDF 4.4.7) and lacks upstream Core 3.x updates.
2. **No dedicated `m5stack-sticks3.json` board file yet**: Neither `pioarduino` nor mainline PlatformIO ships a built-in StickS3 board JSON. Using `board = esp32-s3-devkitc-1` with explicit 8 MB Flash (`default_8MB.csv`) and `qio_opi` memory settings cleanly targets the `ESP32-S3-PICO-1-N8R8`, while `M5Unified` / `M5GFX` handles all board-specific pin and peripheral mapping at runtime via `board_M5StickS3`.
3. **Avoid legacy ESP32-classic flags**: M5Stack's older PlatformIO snippet includes `-mfix-esp32-psram-cache-issue`, which is an ESP32 (Xtensa LX6) workaround and is not needed on ESP32-S3 (Xtensa LX7).

**Primary sources**:
- M5Stack StickS3 Product & Arduino/PlatformIO Docs: https://docs.m5stack.com/en/core/StickS3
- M5Stack Arduino Board Manager Index: https://static-cdn.m5stack.com/resource/arduino/package_m5stack_index.json
- `pioarduino/platform-espressif32` Repository & Releases: https://github.com/pioarduino/platform-espressif32

---

## 2. `M5Unified` / `M5GFX` Versions, Pinmap, and `platformio.ini`

### Required Library Versions
- **Official M5Stack minimum**: `M5Unified >= 0.2.12`, `M5GFX >= 0.2.18`, `M5PM1 >= 1.0.1`.
- **Recommended pin**: **`M5Unified >= 0.3.1`** paired in tandem with **`M5GFX >= 0.3.1`**.
  - `M5Unified` `v0.3.0` / `v0.3.1` fixes a StickS3 speaker initialization bug in `_speaker_enabled_cb_sticks3` where M5PM1 GPIO function register bits overlapped GPIO1 instead of clearing the speaker amplifier enable bits cleanly.
  - `M5Unified` `v0.3.x` includes ES8311 capture arming (`SYSTEM 0x0D` register write while I2S clocks are running via post-start callback) and corrects StickS3 RTC mapping (`RX8130` instead of `PCF8563`).
  - `M5GFX` `v0.3.1` owns the unified runtime board detector (`board_M5StickS3`, board enum index `26`) and `ST7789P3` panel driver.
  - `M5PM1` power management is integrated directly into `M5Unified` (`M5.Power.isCharging()`, `M5.Power.getBatteryLevel()`, and low-level `M5.Power.M5pm1`).

### Verified StickS3 (K150) Hardware Pinmap
- **SoC**: `ESP32-S3-PICO-1-N8R8` (8 MB QIO Flash, 8 MB OPI PSRAM)
- **Display (`ST7789P3`, 1.14" `135x240`)**:
  - `MOSI (SDA)`: `G39` | `SCK (SCL)`: `G40` | `DC (RS)`: `G45` | `CS`: `G41` | `RST`: `G21` | `BL`: `G38`
- **Buttons**:
  - `BtnA`: `GPIO 11` (`G11`)
  - `BtnB`: `GPIO 12` (`G12`)
  - Power button: managed via `M5PM1`
- **Internal I2C Bus (`SDA = G47`, `SCL = G48`)**:
  - `M5PM1` PMIC: `0x6E`
  - `BMI270` 6-axis IMU: `0x68`
  - `ES8311` mono audio codec: `0x18`
- **Audio (`ES8311` + `AW8737` PA)**:
  - `I2S MCLK`: `G18` | `BCLK`: `G17` | `LRCK/WS`: `G15` | `DOUT (DDAC)`: `G14` | `DIN (DADC)`: `G16`
  - Speaker Amplifier Enable (`AW8737`): `M5PM1` `PYG3` (`PYG3_SPK_Pulse`, push-pull output on M5PM1 GPIO3)
- **Battery**: `250 mAh` internal LiPo

### Recommended `platformio.ini`
```ini
[env:m5stack-sticks3]
; Pin to a specific pioarduino release tag URL in production for reproducible builds
platform = https://github.com/pioarduino/platform-espressif32/releases/download/stable/platform-espressif32.zip
board = esp32-s3-devkitc-1
framework = arduino

monitor_speed = 115200
board_upload.flash_size = 8MB
board_build.arduino.partitions = default_8MB.csv
board_build.arduino.memory_type = qio_opi

build_flags =
    -DBOARD_HAS_PSRAM
    -DARDUINO_USB_MODE=1
    -DARDUINO_USB_CDC_ON_BOOT=1

lib_deps =
    m5stack/M5Unified@^0.3.1
    m5stack/M5GFX@^0.3.1
    links2004/WebSockets@^2.6.1
```

**Primary sources**:
- `m5stack/M5Unified` Releases (`v0.3.0`, `v0.3.1`) & `src/M5Unified.inl`: https://github.com/m5stack/M5Unified/releases
- `m5stack/M5GFX` Releases (`v0.3.1`): https://github.com/m5stack/M5GFX/releases
- `m5stack/M5PM1` Repository: https://github.com/m5stack/M5PM1
- M5Stack StickS3 Hardware & Pinmap Docs: https://docs.m5stack.com/en/core/StickS3

---

## 3. `ES8311` Half-Duplex Audio Switching (`M5.Mic` <-> `M5.Speaker`) & Battery Volume Cap

### Shared I2S / Codec Constraint
On the StickS3, `M5.Mic` and `M5.Speaker` share the **ES8311** mono codec and the same I2S peripheral (`mic_cfg.i2s_port = spk_cfg.i2s_port`). They **cannot run concurrently**. Attempting to call `M5.Mic.begin()` while `M5.Speaker` is active (or vice versa) causes I2S driver/clock conflicts or silent capture.

### Battery Power Constraint (`<= 70%` / `< 75%` Volume Cap)
Official M5Stack StickS3 documentation warns that when running on the `250 mAh` internal battery (USB disconnected), speaker volume **must stay below 75%** to prevent `AW8737` amplifier current spikes from causing voltage sag and unexpected brownout reboots.
- `M5.Speaker.setVolume(uint8_t)` uses a **`0–255`** scale.
- To respect the `<= 70%` cap safely, clamp **Chirp** playback volume to **`<= 178`** (`floor(255 * 0.70) = 178`, e.g., `128–160` for crisp Handset Chirps).
- Additionally, keeping `M5.Speaker.end()` called whenever no Chirp is playing disables the `AW8737` PA via `M5PM1 PYG3`, saving battery and preventing PA interference with the onboard IR receiver.

### Exact Half-Duplex Switching Pattern
```cpp
#include <M5Unified.h>

static constexpr uint8_t  kChirpVolumeMax = 178;   // <= 70% of 255 (safe for 250 mAh battery)
static constexpr uint32_t kMicSampleRate  = 16000; // 16 kHz mono PCM for Bridge

void enterSpeakerModeForChirp(float freq_hz, uint32_t duration_ms) {
    // 1. Drain any active Mic DMA transfer and release I2S RX + ES8311 ADC
    if (M5.Mic.isEnabled()) {
        while (M5.Mic.isRecording()) {
            vTaskDelay(1);
        }
        M5.Mic.end();
    }

    // 2. Initialize Speaker (invokes _speaker_enabled_cb_sticks3 -> ES8311 DAC + M5PM1 PYG3 PA enable)
    if (!M5.Speaker.isEnabled()) {
        M5.Speaker.begin();
    }

    // 3. Enforce battery-safe volume cap and play Chirp to completion
    M5.Speaker.setVolume(kChirpVolumeMax);
    M5.Speaker.tone(freq_hz, duration_ms);
    while (M5.Speaker.isPlaying()) {
        vTaskDelay(1);
    }

    // 4. Power down AW8737 PA immediately after Chirp to save battery and release I2S TX
    M5.Speaker.end();
}

void enterMicModeForDictationSession() {
    // 1. Ensure Speaker is finished and shut down (disables AW8737 via M5PM1 PYG3)
    if (M5.Speaker.isEnabled()) {
        while (M5.Speaker.isPlaying()) {
            vTaskDelay(1);
        }
        M5.Speaker.end();
    }

    // 2. Configure 16 kHz mono capture and start Mic (arms ES8311 SYSTEM 0x0D post-start)
    auto mic_cfg = M5.Mic.config();
    mic_cfg.sample_rate = kMicSampleRate;
    mic_cfg.stereo = false;
    M5.Mic.config(mic_cfg);

    if (!M5.Mic.isEnabled()) {
        M5.Mic.begin();
    }
}
```
- During a **Dictation Session**, Core 1 calls `M5.Mic.record(int16_t* buf, size_t samples, 16000)` in a double-buffered loop (e.g., 320 samples = 20 ms = 640 bytes per chunk) and pushes the raw 16-bit little-endian PCM frames into a PSRAM ring buffer.
- Note that `M5.begin()` enables `M5.Speaker` by default; call `M5.Speaker.end()` at the end of `setup()` (after any startup Chirp) so the Handset idles with the `AW8737` PA off.

**Primary sources**:
- `m5stack/M5Unified` (`src/M5Unified.inl`, `Mic_Class`, `Speaker_Class`, `examples/Basic/Microphone`): https://github.com/m5stack/M5Unified
- M5Stack StickS3 Audio & Battery Precaution Docs: https://docs.m5stack.com/en/core/StickS3

---

## 4. WebSocket Client Library for Dual-Core FreeRTOS PCM Streaming

| Criterion | `Links2004/arduinoWebSockets` (`links2004/WebSockets`) | `espressif/esp_websocket_client` (`esp-protocols`) |
| :--- | :--- | :--- |
| **Pure `framework = arduino` (`pioarduino` / IDF 5.x)** | Works out of the box via `lib_deps` | **Not exposed by default** in IDF 5.x Arduino builds (`esp_websocket_client.h` missing); requires hybrid `framework = arduino, espidf` + `src/idf_component.yml` |
| **Binary PCM Frames** | `webSocket.sendBIN(const uint8_t*, size_t)` (RFC 6455 opcode `0x02`) | `esp_websocket_client_send_bin(client, data, len, timeout)` (opcode `0x02`) |
| **`TCP_NODELAY`** | **Enabled automatically** on ESP32 (`client->tcp->setNoDelay(true)` in `WebSocketsClient.cpp`) | Managed via underlying `esp_transport_tcp` (requires IDF transport/socket option tuning if needed) |
| **FreeRTOS Dual-Core Model** | **Not thread-safe**: `loop()` and `sendBIN()` must run on a single dedicated Core 0 task | Runs its own internal FreeRTOS task; `send_bin` is mutex-protected across tasks |
| **Build Complexity** | Low (standard PlatformIO Arduino library) | Medium-High (requires ESP-IDF component manager + `sdkconfig`) |

### Recommendation
Use **`Links2004/arduinoWebSockets`** (`links2004/WebSockets@^2.6.1`) on **Core 0** under pure `pioarduino` `framework = arduino`, paired with a **PSRAM ring buffer** decoupling Core 1 and Core 0:

1. **Core 1 (Audio / UI Task)**:
   - Runs `M5.update()`, LCD rendering, Chirp transitions, and `M5.Mic.record(..., 16000)`.
   - Allocates a PSRAM ring buffer (`heap_caps_malloc(..., MALLOC_CAP_SPIRAM)`) sized for several seconds of 16 kHz mono 16-bit PCM (e.g., 128 KB ≈ 4 seconds at 32 KB/s) to absorb Wi-Fi jitter.
   - Never touches the `WebSocketsClient` instance directly.
2. **Core 0 (Network / Bridge Task)**:
   - Owns Wi-Fi, mDNS discovery of the **Bridge**, and the `WebSocketsClient` instance.
   - Runs `webSocket.loop()` and drains available 20–40 ms PCM chunks (640–1280 bytes) from the PSRAM ring buffer via `webSocket.sendBIN(chunk, len)`.
   - Because `Links2004/arduinoWebSockets` automatically sets `TCP_NODELAY` (`setNoDelay(true)`) on ESP32 sockets, each 640–1280 byte PCM frame is transmitted immediately without Nagle's 200 ms delay.
3. **Escape Hatch**: Wrap `WebSocketsClient` behind a small `BridgeTransport` interface. If the project later adopts hybrid `framework = arduino, espidf`, swapping in `espressif/esp_websocket_client` via `src/idf_component.yml` (`espressif/esp_websocket_client: "^1.1.0"`) is isolated to one file.

**Primary sources**:
- `Links2004/arduinoWebSockets` (`src/WebSocketsClient.cpp`, releases): https://github.com/Links2004/arduinoWebSockets
- Espressif `esp_websocket_client` API Reference: https://docs.espressif.com/projects/esp-protocols/esp_websocket_client/docs/latest/en/index.html
- `espressif/esp-protocols` Component Repository: https://github.com/espressif/esp-protocols
