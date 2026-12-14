# M5Stack StickS3 – Trådlös Push-to-Talk (Specifikation)

> **Status:** Beslutsklar och verifierad (Fas 1 + Fas 2). Alla tekniska och UX-relaterade beslut är låsta via [Wayfinder: M5Stack StickS3 Wireless Push-to-Talk (Phase 1 & 2)](https://github.com/jnordlund/ptt-m5-diktamen/issues/1).  
> **Fas 3 (Bridge som menyradsapp):** Specificerad i [avsnitt 9](#9-fas-3--bridge-som-menyradsapp), beslut i [ADR-0001](./docs/adr/0001-bridge-as-menu-bar-app.md).  
> **Domänordlista:** Se [GLOSSARY.md](./GLOSSARY.md) (**Handset**, **Bridge**, **Dictation Session**, **Chirp**, **Status Menu**, **Input Gain**, **Silence Gate**).

---

## 1. Översikt & Mål
Bygga en dedikerad, trådlös "walkie-talkie" för svensk röstdiktering (inkl. svengelska fackord) mellan en **Handset** (M5Stack StickS3) och en lokal **Bridge** på macOS (Apple Silicon).

Användaren håller inne `BtnA` på **Handset** och pratar. Ljudet spelas omedelbart in i enhetens PSRAM och strömmas över Wi-Fi/WebSocket till **Bridge**, som transkriberar talet direkt i RAM med den lokala GGUF-modellen `pianissimo-sv-Q8_0.gguf` på Apple Metal, klistrar in texten vid markören utan att förstöra användarens urklipp, och skickar tillbaka den transkriberade texten som visuell kvittens på **Handset**-skärmen.

### Designprinciper
- **Zero-Loss Start:** Inspelning till **Handset**:s `4 MB` PSRAM-ringbuffert startar inom <50 ms vid knapptryck – även om Wi-Fi/WebSocket återansluter tappas aldrig första stavelsen.
- **Ultralåg latens:** Ingen omväg via virtuella ljudkort. Buffrat ljud spolas ikapp i burst över TCP (`TCP_NODELAY`) och transkriberas direkt i RAM via `transcribe.cpp` på Apple M5 Metal (~18 ms verifierat på varm 0.5 s-körning).
- **Zero-Config Discovery:** Automatisk upptäckt på LAN via Bonjour/mDNS (`_m5ptt._tcp.local.`), med valfri fallback-IP i `secrets.h`.
- **Tydlig fysisk feedback:** Korta walkie-talkie-**Chirps**, live VU-meter, radbruten svensk textkvittens (`åäö`) och avbryt-funktion.

### Out of Scope (denna leverans)
- Fas 3 Smart-läge på `BtnB` (LLM-städning, översättning, auto-`Enter`).
- Fas 3 Deep Sleep och `BMI270` IMU *lyft-för-att-väcka*.
- Helengelska dikteringslägen eller sekundär engelsk modell.
- macOS menyrad-GUI (CLI/`launchd`-bakgrundsprocess räcker). *Specificeras som Fas 3 i [avsnitt 9](#9-fas-3--bridge-som-menyradsapp).*

---

## 2. Hårdvara & Verifierad Miljö

### Handset: M5Stack StickS3 (SKU `K150`)
| Komponent | Specifikation | Verifierade detaljer |
| :--- | :--- | :--- |
| **SoC** | `ESP32-S3-PICO-1-N8R8` | Dual-core LX7 @ 240 MHz, 8 MB QIO Flash, 8 MB OPI PSRAM |
| **USB-C Serial** | Espressif USB JTAG/serial | Verifierad port `/dev/cu.usbmodem1101` (`VID:PID=303A:1001`) |
| **Mikrofon & Codec** | MEMS-mick (~65 dB SNR) + `ES8311` | I2C `0x18`, I2S `G14–G18` (**delas half-duplex** mellan mick & högtalare) |
| **Högtalare & PA** | 8Ω 1W + `AW8737` | PA styrs via `M5PM1 PYG3`. **Volymtak `<= 178/255` (70 %)** på batteri; `M5.Speaker.end()` i vila |
| **Skärm** | 1.14" IPS LCD (`135 × 240`, `ST7789P3`) | Stående porträttläge (`rotation = 0`), hanteras via `M5GFX@^0.3.1` |
| **Knappar** | `BtnA` (`GPIO 11`, fram), `BtnB` (`GPIO 12`, sida) | Hanteras via `M5Unified@^0.3.1` |
| **Batteri & PMIC** | 250 mAh LiPo + `M5PM1` (`0x6E`) | Laddstatus via `M5.Power.isCharging()` / `getBatteryLevel()` |

### Värddator: MacBook (Apple M5, 24 GB RAM)
- **Installerade verktyg:** `cargo`, `cmake 4.5.1`, `platformio 6.2.0`, Xcode CLI Tools.
- **Behörigheter i macOS:** **Tillgänglighet (Accessibility / TCC)** kopplad direkt till den kompilerade `ptt-bridge`-binären (för `CGEventPost` `Cmd+V`).

---

## 3. Systemarkitektur

```mermaid
sequenceDiagram
    participant U as Användare
    participant H as Handset (StickS3: Core 1 Audio/UI, Core 0 Net)
    participant B as Bridge (Rust + transcribe.cpp Metal)
    participant OS as Aktivt fönster i macOS

    U->>H: Håller inne BtnA
    H->>H: Start-Chirp (35 ms, 880 Hz) -> Speaker.end() -> Mic.begin() (16 kHz)
    H->>B: WS Connect (Authorization: Bearer <token>) + {"type":"start"}
    loop Medan BtnA hålls inne (max 60 s)
        H->>B: Binära PCM-ramar (40 ms = 1280 B, burst ur 4 MB PSRAM)
        H->>H: Ritar röd "ON AIR", tid & live VU-meter (~30 FPS)
    end
    U->>H: Släpper BtnA
    H->>H: Mic.end() -> Stop-Chirp (30 ms, 660 Hz) -> "Transkriberar..."
    H->>B: {"type":"stop", "session_id": N}
    B->>B: Längd- (>=250 ms) & RMS-koll -> varm pianissimo-sv-Q8_0.gguf (Metal)
    B->>OS: Spara NSPasteboard -> skriv text -> Cmd+V -> 150 ms -> återställ NSPasteboard
    B->>H: {"type":"result", "session_id": N, "text": "...", "latency_ms": 85}
    H->>H: Visar grön kvittens + radbruten svensk text i 4 s
```

---

## 4. Nätverks- & Kommunikationsprotokoll (v1)

### Upptäckt & Autentisering
- **mDNS / Bonjour:** **Bridge** annonserar `_m5ptt._tcp.local.` (defaultport `8765`, TXT `v=1`). **Handset** gör mDNS-uppslag med `3 s` timeout och faller tillbaka till valfri `FALLBACK_BRIDGE_HOST`/`PORT` i `secrets.h`. Vid bortfall re-körs mDNS.
- **Wi-Fi-provisionering:** 2–3 kända Wi-Fi-nätverk (t.ex. hemma + mobil-hotspot) konfigureras i gitignored `firmware/include/secrets.h`.
- **LAN-autentisering:** **Handset** skickar delad hemlig token som HTTP-header `Authorization: Bearer <token>` vid WebSocket-uppgradering (`webSocket.setExtraHeaders(...)`). **Bridge** (`tokio-tungstenite::accept_hdr_async`) jämför i konstant tid och avvisar fel/saknad token med HTTP `401 Unauthorized` före uppgradering. Ingen lokal TLS.

### Framing, Keepalive & Buffertgränser
- **Ljudformat (Binary frames):** Rå `16 000 Hz`, `16-bit signed LE`, mono PCM.
  - Chunk-storlek: **`40 ms` (`640 samples` = `1280 bytes`)** per binär WebSocket-ram med `TCP_NODELAY` (plus eventuell slatt vid `stop`).
- **Keepalive:** WebSocket Ping/Pong var `45 s` (`3 s` timeout, 2 missar → reconnect). Varje ping väcker radion ur Modem Sleep, så intervallet hålls glest.
- **Light sleep (endast på batteri):** Firmware byggs med `CONFIG_PM_ENABLE` + `CONFIG_FREERTOS_USE_TICKLESS_IDLE` (pioarduino `custom_sdkconfig`). När skärmen är släckt, inget ljud är aktivt, ingen session pågår och ingen USB-C-spänning finns (M5PM1 VBUS < 4 V) släpps PM-låsen: CPU skalar ned till 40 MHz och chipet går i automatisk light sleep mellan Wi-Fi-beacons. All VBUS (dator eller laddare) håller chipet vaket så att USB Serial/JTAG alltid går att flasha och logga. Uppmätt: ~54 % av batteritiden i light sleep (~7 400 sovperioder på ~200 s), oförändrad diktering från viloläge.
- **Radio-vila:** Efter `20 min` utan knapptryck (och utan pågående session eller köade meddelanden) stängs Wi-Fi av helt. Nästa BtnA/BtnB-tryck slår på det igen och återansluter direkt till senaste AP (känd kanal/BSSID, uppmätt `~1.25 s`) och senaste **Bridge**-adress utan mDNS. Inspelning startar omedelbart och buffras i PSRAM medan länken kommer tillbaka.
- **PSRAM-buffert & burst-ikappspolning:** `4 MB` cirkulär ringbuffert i PSRAM (~128 s kapacitet). Om **Handset** startar inspelning medan WebSocket återansluter buffrar Core 1 från millisekund 0; när `hello` mottas skickar Core 0 `start` och spolar ikapp buffrade `40 ms`-ramar i tät burst.
- **Maxlängd per Dictation Session:** `60 s` (`1.92 MB`, kontrolleras i både **Handset** och **Bridge**). Når man taket skickar **Handset** automatiskt `stop` + dubbel-**Chirp**.
- **Timeout efter `stop`:** Om **Bridge** inte kan nås inom `10 s` efter släppt knapp kastas sessionen lokalt med `"Ingen kontakt"` (så gammalt tal aldrig klistras in i fel fönster långt senare).

### JSON-meddelanden (Text frames)
- **Bridge → Handset:**
  - `{"type":"hello","v":1,"model":"pianissimo-sv-Q8_0","ready":true}`
  - `{"type":"result","session_id":42,"text":"Hej världen.","latency_ms":85}`
  - `{"type":"empty","session_id":42,"reason":"silence"|"too_short"|"blank"}`
  - `{"type":"error","session_id":42,"code":"...","message":"..."}` *(valfritt `session_id` för anslutningsfel)*
- **Handset → Bridge:**
  - `{"type":"start","session_id":42,"sample_rate":16000,"battery_pct":84}`
  - `{"type":"stop","session_id":42}`
  - `{"type":"cancel","session_id":42}`
  - `{"type":"enter"}` *(skickar `Return`-tangenttryckning via **Bridge** i aktivt fönster)*

---

## 5. Handset Firmware-specifikation (`firmware/`)

### Toolchain & `platformio.ini` (Verifierad)
- **Plattform:** `pioarduino/platform-espressif32` (Arduino Core 3.x / ESP-IDF 5.x) med `board = esp32-s3-devkitc-1`, `board_upload.flash_size = 8MB`, `board_build.arduino.partitions = default_8MB.csv`, `board_build.arduino.memory_type = qio_opi`.
- **Flaggor:** `-DBOARD_HAS_PSRAM -DARDUINO_USB_MODE=1 -DARDUINO_USB_CDC_ON_BOOT=1` *(ej `-mfix-esp32-psram-cache-issue`)*.
- **Bibliotek:** `m5stack/M5Unified@^0.3.1`, `m5stack/M5GFX@^0.3.1`, `links2004/WebSockets@^2.6.1`.

### Dual-Core Arkitektur & ES8311 Half-Duplex
- **Core 1 (Audio & UI):** Kör `M5.update()`, LCD-rendering (~30 FPS), half-duplex Speaker/Mic-växling, och `M5.Mic.record(..., 16000)` i `20 ms`-steg (`320 samples`) rakt in i PSRAM-ringbufferten.
- **Core 0 (Nätverk):** Äger Wi-Fi, mDNS och `WebSocketsClient` (ej trådsäker – både `loop()` och `sendBIN()` körs exklusivt på Core 0). Tömmer `1280 B`-ramar från ringbufferten.
- **Strict Half-Duplex:** Töm alltid `isRecording()`/`isPlaying()` och anropa `M5.Speaker.end()` före `M5.Mic.begin()` och tvärtom. Lämna `M5.Speaker.end()` aktivt i vila så `AW8737` PA via `M5PM1 PYG3` är avstängd.

### Skärm-UX (`135 × 240`, porträtt `rotation = 0`)
- **Fast topplist (~24 px):** Anslutningsprick (grön = redo, gul = ansluter, röd = offline), tyst-ikon (vid mute), batteriprocent (röd `< 15 %`) + laddikon vid USB-C.
- **5 huvudlägen:**
  1. **Idle:** `REDO` / `ANSLUTER...`. Backlight släcks efter `15 s` inaktivitet (även på USB-C).
  2. **ON AIR:** Röd ram + `ON AIR`, tidräknare (`00:04 / 60s`), live **VU-meter** (~30 FPS) + gul `BUFFRAR`-badge om Wi-Fi håller på att återansluta.
  3. **Transcribing:** `"Transkriberar..."`.
  4. **Result:** Grön bock + `latency_ms` + radbruten svensk text (`M5GFX` UTF-8-typsnitt med `åäö`, klipps med `...` efter ~5–6 rader) i `4 s`.
  5. **Empty / Cancelled / Error:** `"Tystnad"`, `"Avbruten"`, `"Ingen kontakt"` eller felkod i `1.5–2 s`.

### Chirps & Knappschema
- **Volym:** `140/255` (~55 %, säkert under batteritaket `178/255` = 70 %).
  - **Start-Chirp:** `35 ms` @ `880 Hz` → `Speaker.end()` → `Mic.begin()` (<50 ms total växling).
  - **Stop-Chirp:** `30 ms` @ `660 Hz` direkt efter `Mic.end()`.
  - **Cancel-Chirp:** Fallande 2-ton (`660 Hz` `35 ms` → `440 Hz` `45 ms`).
  - **Fel / 60 s-tak:** Dubbel-pip @ `520 Hz`.
- **Knappar:**
  - **Håll inne `BtnA`:** Push-to-Talk (**Dictation Session**).
  - **Tryck `BtnB` *under* inspelning:** **Avbryt (`cancel`)** – kastar buffert, skickar `cancel`, spelar Cancel-**Chirp**, visar `"Avbruten"`, ignorerar `BtnA` tills släppt.
  - **Dubbelklick `BtnB` i vila:** Växla **Chirp**-ljud På/Tyst (sparas i NVS/`Preferences`).
  - **Enkelklick `BtnB` när skärmen är släckt:** Väck skärmen i `5 s` för att kolla batteri och **Bridge**-status (skickar **inte** `enter`).
  - **Enkelklick `BtnB` när skärmen är tänd (ej under inspelning):** Skicka `{"type":"enter"}` till **Bridge** för att bekräfta/skicka inmatad text med `Return`.

---

## 6. Bridge-specifikation (`bridge/`)

### Teknikstack (Rust)
- **Språk:** **Rust** (en enda nativ Mach-O-binär `ptt-bridge`, paketerad som `PTT Bridge.app` med egen macOS Accessibility TCC-post; se §9).
- **Inferens:** `transcribe-cpp = { version = "0.6", features = ["metal"] }` (`handy-computer/transcribe.cpp` på Apple Metal).
- **WebSocket & Async:** `tokio` + `tokio-tungstenite`.
- **mDNS:** `mdns-sd` (eller `dns-sd-native`) för `_m5ptt._tcp.local.`.
- **macOS Paste & Clipboard:** `objc2-app-kit` + `objc2-foundation` (`NSPasteboard`) samt `core-graphics` (`CGEventPost(HID)` + `AXIsProcessTrusted` vid start).

### Transkribering, Filter & Samtidighet
- **Modell:** `/Users/jnordlund/Library/Application Support/com.pais.handy/models/pianissimo-sv-Q8_0.gguf` laddas en gång vid start (`Model::load`), förvärms med `0.5 s` tystnad, och körs med `RunOptions { language: Some("sv".into()), .. }`.
- **Tystnads- & kortklippsfilter:** Avvisa klipp kortare än `min_duration_ms = 250` (`too_short`) eller under normaliserad RMS-tröskel `min_rms = 0.04` (`silence`, kalibrerad mot fysiska StickS3:s MEMS-mikrofon). Rör aldrig urklippet om Pianissimo returnerar tomt/whitespace (`blank`).
- **Samtidighet:** En aktiv **Handset**-anslutning åt gången (ny giltig anslutning ersätter en gammal hängande). **Dictation Sessions** serialiseras i en kö så snabba knapptryck i rad aldrig tappar tal eller krockar vid urklippsåterställning.

### Urklippsbevarande Inklistring (`Cmd+V`) & `Return`
1. Läs och spara samtliga `NSPasteboardItem` (alla UTI-typer och rå `NSData` så bilder/rik text/filer bevaras).
2. Skriv transkriberad text som UTF-8 (`trailing_space = false` som default, konfigurerbart).
3. Skicka `Cmd+V` (keycode `0x09` + Command-flagga) via `CGEventPost(HID)`.
4. Vänta `restore_delay_ms = 150` (konfigurerbart) och återställ ursprungligt `NSPasteboard`.
5. Vid `{"type":"enter"}` från **Handset** skickas en vanlig `Return`-tangenttryckning (keycode `0x24`, inga modifierare) via `CGEventPost(HID)` utan att röra `NSPasteboard` (serialiserat efter eventuella pågående **Dictation Sessions** i arbetskön så inklistring alltid hinner klart före `Return`).

### Konfiguration & drift
- Default sökväg: `~/.config/ptt-m5-diktamen/config.toml` (överskrivbar med `--config <path>`).
- Körs som `/Applications/PTT Bridge.app` med start vid inloggning via `SMAppService` och loggning till `~/Library/Logs/ptt-bridge.log` (se §9 och `bridge/macos/README.md`). Den tidigare `launchd`-mallen ersätts.

---

## 7. Projektstruktur

```text
ptt-m5-diktamen/
├── AGENTS.md
├── GLOSSARY.md
├── spec.md                  # Denna beslutsklara specifikation
├── docs/agents/             # Issue tracker, triage labels & domain docs
├── docs/adr/                # Arkitekturbeslut (ADR-0001: Bridge som menyradsapp)
├── bridge/                  # Rust-projekt (ptt-bridge)
│   ├── Cargo.toml
│   ├── config.example.toml
│   ├── macos/
│   │   ├── Info.plist       # Bundle-ID se.jnordlund.ptt-bridge, LSUIElement
│   │   ├── AppIcon.icns     # Appikon (walkie-talkie)
│   │   ├── menubar/         # Mallbilder för menyradsikonen, en per tillstånd
│   │   ├── make-icons.swift # Ritar appikonen och menyradsikonerna
│   │   └── README.md        # Installation, signering, Hjälpmedel, utvecklingsläge
│   ├── scripts/
│   │   ├── install-app.sh   # Bygg, signera, installera i /Applications, pensionera LaunchAgent
│   │   └── make-icons.sh    # Generera AppIcon.icns och menubar/*.png
│   ├── src/
│   │   ├── main.rs          # CLI (--headless), loggning & uppstart
│   │   ├── app.rs           # Menyradsappen: AppKit, Status Menu, start vid inloggning
│   │   ├── status.rs        # Status Menu-modell (ren, testbar) & BridgeEvent
│   │   ├── service.rs       # Starta/pausa/stänga Bridge
│   │   ├── settings.rs      # config.toml: läs, skriv tillbaka (toml_edit), bevaka
│   │   ├── config.rs        # Config-typer & validering
│   │   ├── ws.rs            # tokio-tungstenite WS + Bearer auth
│   │   ├── mdns.rs          # _m5ptt._tcp-annonsering
│   │   ├── protocol.rs      # v1 JSON-meddelanden & validering
│   │   ├── session.rs       # Dictation Session-kö: filter, Input Gain, transkribering
│   │   ├── gain.rs          # Input Gain
│   │   ├── model.rs         # Modellista & Model Swap
│   │   ├── transcriber.rs   # transcribe-cpp (Metal), laddning & förvärmning
│   │   ├── paster.rs        # Multi-type NSPasteboard save/restore + CGEvent Cmd+V
│   │   └── logging.rs       # Roterande loggfil
│   └── tests/
└── firmware/                # PlatformIO-projekt (M5Stack StickS3)
    ├── platformio.ini       # pioarduino + M5Unified@^0.3.1 + WebSockets@^2.6.1
    ├── include/
    │   ├── config.h         # Konstanter, UX-tider & buffertstorlek
    │   └── secrets.example.h # Mall för Wi-Fi-lista, token & fallback-IP
    └── src/
        ├── main.cpp         # Tillståndsmaskin, BtnA/BtnB & FreeRTOS-tasks
        ├── audio.cpp        # ES8311 half-duplex, Chirps & 4 MB PSRAM-ringbuffert
        ├── net.cpp          # Core 0: Wi-Fi, mDNS, WebSocket & burst-flush
        └── ui.cpp           # 135x240 porträtt-UI: topplist, ON AIR, VU, åäö-preview
```

---

## 8. Verifierade kalibreringsvärden (Handset + Bridge)
Empiriskt uppmätta på fysiska M5Stack StickS3 (**Handset**, `ES8311` + `M5Unified@0.3.1` med default `ADC_VOLUME=0xFF`, `magnification=16`) i vanlig rumsmiljö:
- **MEMS-mikrofon RMS (`min_rms = 0.04`):**
  - Tyst rum (utan tal, 2–3 s): `RMS ≈ 0.026 – 0.034` → avvisas direkt som `empty` (`silence` / `"Tystnad"`) utan Metal-inferens.
  - Lågmält svenskt tal (~15–30 cm): `RMS ≈ 0.160` (~4× över tröskeln).
  - Normalt svenskt tal: `RMS ≈ 0.231` (~5.8× över tröskeln).
  - Nära munnen (normal röst): `RMS ≈ 0.131 – 0.176`.
  - Normalt tal på armlängds avstånd (~40–50 cm, 1.2–1.9 s): `RMS ≈ 0.050 – 0.063`. Den tidigare tröskeln `0.06` avvisade 4 av 6 sådana klipp som `"Tystnad"`; `0.04` släpper igenom alla och ligger fortfarande över rumsbruset. RMS beräknas över hela klippet, så pauser och tystnad före/efter talet sänker värdet.
  - Live **VU-meter**-intervall kalibrerat till `-28 dBFS .. -4 dBFS` så rumsbrus (`<= 0.034`) håller `0` segment och lågmält/normalt tal ger tydligt utslag.
- **Wi-Fi Modem Sleep (`WIFI_PS_MIN_MODEM`):**
  - Aktiveras automatiskt efter `kWifiModemSleepGraceMs = 2000 ms` stabilt `Idle` (ansluten **Bridge** utan väntande kontrollmeddelanden) och lägger Core 0 på `kWifiModemSleepIdleTickMs = 10 ms` tick-vila.
  - Väcks omedelbart tillbaka till `WIFI_PS_NONE` före Wi-Fi-återanslutning samt vid `BtnA`-tryck (`<= 10 ms` vakningstid på Core 0; total Start-**Chirp** + `M5.Mic.begin()` uppmätt till `61–69 ms` inkl. 35 ms Start-**Chirp**, med 0 tappade första stavelser tack vare PSRAM-buffring).
  - Batteridrift (250 mAh LiPo) med `140/255`-**Chirps** verifierad utan brownout-omstarter.

---

## 9. Fas 3 – Bridge som menyradsapp

> **Status:** Beslutad, ej implementerad. Beslutet att ersätta `launchd`-tjänsten med en menyradsapp är dokumenterat i [ADR-0001](./docs/adr/0001-bridge-as-menu-bar-app.md). Uppdelning i implementationsärenden sker i GitHub-issues under Fas 3-paraplyet.

### Mål
**Bridge** körs som en liten menyradsapp, `PTT Bridge.app`, installerad i `/Applications`. Den ersätter LaunchAgent-plisten. Appen visar status och låter användaren ändra de vanligaste inställningarna utan att redigera `config.toml` eller starta om, bland annat **Input Gain**, känslighet och transkriberingsmodell.

### Arkitektur (endast Rust)
- **En process, en binär:** samma Rust-crate (`ptt-bridge`) byggs till `PTT Bridge.app/Contents/MacOS/ptt-bridge`. Ingen Swift, ingen Tauri, ingen hjälpprocess. Appen får därmed en egen post för Hjälpmedel (Accessibility) i TCC.
- **Trådmodell:** AppKit äger huvudtråden (`NSApplication` med `NSApplicationActivationPolicy::Accessory`). `tokio`-runtime med WebSocket, mDNS och Dictation-kö körs på bakgrundstrådar. Status skickas från runtime till UI via kanal och läggs på huvudtråden. Ändringar från menyn skickas tillbaka via samma inställningslager.
- **Menyrad:** `NSStatusItem` + `NSMenu` via `objc2-app-kit` (finns redan som beroende). Inga inställningsfönster; allt som inte får plats i menyn redigeras i `config.toml` via "Öppna config.toml…".
- **Headless-läge kvar:** `ptt-bridge --headless` kör Bridge utan menyrad, som idag. Det används för utveckling och felsökning (`cargo run -- --headless`).
- **Bundle:** `CFBundleIdentifier = se.jnordlund.ptt-bridge`, `LSUIElement = true` (ingen Dock-ikon), `LSMinimumSystemVersion = 13.0`.

### Statusmenyn (**Status Menu**)
Ikonen i menyraden är en walkie-talkie (samma motiv som appikonen) som visar tillstånd: *redo*, *Dictation Session pågår* (radiovågor), *laddar modell* (timglas), *pausad* (paus) och *åtgärd krävs* (utropstecken; saknad Hjälpmedel-behörighet, modell som inte gick att ladda).

```text
● Handset ansluten · 192.168.1.42 · 🔋 78 %
  Modell: pianissimo-sv-Q8_0 · senast 212 ms
─────────────────────────────
  Förstärkning            ▸  Av · +6 dB · +12 dB · +18 dB · Auto
  Känslighet              ▸  Låg · Normal · Hög
  Modell                  ▸  ✓ pianissimo-sv-Q8_0
                             kb-whisper-small-q5_0
                             kb-whisper-medium-q5_0
                             kb-whisper-large-q5_0
                             ──────
                             Välj fil…
  Språk                   ▸  ✓ Svenska · Automatiskt
  Avslutande mellanslag      (bock)
  Ordlista: 12 termer…       (öppnar config.toml)
─────────────────────────────
  Pausa diktering            (bock)
  Starta vid inloggning      (bock)
─────────────────────────────
  Kopiera auth-token
  Öppna config.toml…
  Visa logg…
  Starta om Bridge
  Avsluta PTT Bridge
```

- **Statusrader (bara visning):** om **Handset** är ansluten eller frånkopplad, Handsets IP, senaste batteriprocent (från `start.battery_pct`), laddad modell och senaste transkriberingslatens.
- **Saknad Hjälpmedel-behörighet:** överst visas "⚠ Ge behörighet för Hjälpmedel…". Posten anropar `AXIsProcessTrustedWithOptions` med prompt och öppnar rätt panel i Systeminställningar. Behörigheten kontrolleras igen periodiskt tills den finns.

### Inställningar

| Meny | `config.toml`-nyckel | Värden | Default | Tillämpas |
|---|---|---|---|---|
| Förstärkning | `input_gain` | `"off"`, `"+6db"`, `"+12db"`, `"+18db"`, `"auto"` | `"off"` | Nästa **Dictation Session** |
| Känslighet | `min_rms` | Låg `0.06` · Normal `0.04` · Hög `0.035` (eget värde i filen visas som "Eget (x)") | `0.04` | Nästa **Dictation Session** |
| Modell | `model_path` | `.gguf`/`.bin` i modellmappen, eller valfri fil | Pianissimo | Efter laddning (hot-swap) |
| Språk | `language` | `"sv"` · `"auto"` | `"sv"` | Nästa **Dictation Session** |
| Avslutande mellanslag | `trailing_space` | `true`/`false` | `false` | Nästa **Dictation Session** |
| Ordlista | `vocabulary` | Lista med egna termer, redigeras i `config.toml` | `[]` | Nästa **Dictation Session** |
| Pausa diktering | *(sparas inte)* | – | av | Direkt |
| Starta vid inloggning | *(`SMAppService`)* | – | på efter installation | Direkt |

Nätverksinställningarna `bind_addr`, `port` och `auth_token` redigeras bara i `config.toml` och börjar gälla efter "Starta om Bridge".

### **Input Gain** (mjukvaruförstärkning)
- Förstärkningen läggs på i **Bridge**, på `f32`-PCM, **efter** **Silence Gate** och **före** transkriberingen. Tystnadsfiltret (`min_rms`) mäter alltså alltid den oförstärkta mikrofonnivån, så kalibreringen i [avsnitt 8](#8-verifierade-kalibreringsvärden-handset--bridge) gäller oavsett förstärkning. Att höja förstärkningen släpper därför aldrig igenom rumsbrus som tal; det är känsligheten som styr den saken.
- Fasta steg: `+6 dB` (×2), `+12 dB` (×4) och `+18 dB` (×8). Proverna klipps hårt till `[-1.0, 1.0]`.
- **Auto:** toppnormalisering av hela klippet till `-1 dBFS`, begränsad till högst `+24 dB` och aldrig under `0 dB` (Auto dämpar aldrig).
- **Handset** påverkas inte: VU-metern och den analoga mikrofonförstärkningen i `ES8311` är oförändrade. Riktig mikrofonförstärkning på Handset (protokolltillägg och NVS) är en senare utökning och ingår inte i Fas 3.

### Modellval & hot-swap
- **Lista:** menyn listar `*.gguf` och `*.bin` i mappen där nuvarande `model_path` ligger (default `~/Library/Application Support/com.pais.handy/models/`), sorterade på namn. "Välj fil…" öppnar `NSOpenPanel`.
- **Format:** `transcribe-cpp` 0.6 läser GGUF och whisper.cpp-`.bin` och känner av formatet på filhuvudet. Därför fungerar både `pianissimo-sv-Q8_0.gguf` (Parakeet) och `kb-whisper-*-q5_0.bin` (Whisper).
- **Hot-swap:** den nya modellen laddas och förvärms (`0.5 s` tystnad) på en bakgrundstråd medan den gamla fortsätter att betjäna **Dictation Sessions**. När den nya är klar byts den in atomiskt mellan två sessioner och den gamla släpps. Vid fel behålls den gamla modellen, menyn visar felet och `model_path` skrivs inte.
- **Handset** behöver inte meddelas. Modellnamnet i nästa `hello` (vid återanslutning) speglar den nya modellen.

### Ordlista (egna termer)
- `vocabulary = ["Klang", "StickS3", …]` skickas som `RunOptions::vocabulary` i prioritetsordning.
- Stödet beror på modellen: Bridge frågar `model.supports(Feature::Vocabulary)` efter varje modellbyte. Om stöd saknas visas menyraden som "Ordlista: stöds inte av <modell>" (gråad) och listan skickas inte, så transcribe.cpp inte loggar varningar.

### Pausa diktering
När diktering är pausad stänger **Bridge** sin WebSocket-lyssnare och avregistrerar mDNS-tjänsten. **Handset** visar då *offline* (röd prick) genom sitt befintliga beteende, så det behövs ingen protokolländring. När pausen hävs öppnas lyssnaren och mDNS-annonseringen startar igen.

### Konfiguration & persistens
- `~/.config/ptt-m5-diktamen/config.toml` är fortfarande den enda sanningskällan. Ändringar från menyn skrivs tillbaka med `toml_edit`, så användarens kommentarer och ordning bevaras.
- Bridge bevakar filen och laddar om när den ändras utifrån. Ogiltig TOML loggas, visas i menyn, och den senast giltiga konfigurationen fortsätter att gälla.
- Saknas filen vid första start skapas den från defaultvärden med en slumpad `auth_token`. Menyn visar "Kopiera auth-token" så att token kan föras över till Handsets `secrets.h`.

### Loggning
Utan `launchd` finns ingen stdout-omdirigering, så appen skriver själv `tracing`-loggen till `~/Library/Logs/ptt-bridge.log` (samma sökväg som idag). Filen roteras vid `10 MB` och en tidigare fil behålls. "Visa logg…" öppnar filen i Console.app.

### Installation, signering & start vid inloggning
- **Installation:** `bridge/scripts/install-app.sh` bygger `--release`, sätter ihop `PTT Bridge.app` från `bridge/macos/Info.plist` och ikonen, signerar, kopierar till `/Applications` med `ditto`, stoppar och tar bort den gamla LaunchAgent (`launchctl bootout` + radera plisten) och startar appen. Första starten från `/Applications` slår på start vid inloggning; slås den av i menyn förblir den av.
- **Signering:** med en fast identitet (`PTT_SIGN_IDENTITY`, t.ex. `Apple Development: …`) och ett stabilt bundle-ID. Då knyts Hjälpmedel-behörigheten till appens designated requirement och finns kvar efter ombyggnad. Ad hoc-signering (`-`) är tillåten men skriptet varnar för att behörigheten kan behöva ges på nytt efter varje bygge.
- **Start vid inloggning:** `SMAppService.mainApp` (`register`/`unregister`) ersätter `launchd`-plisten. Bocken i menyn speglar `SMAppService.status` och visas bara när appen körs från `/Applications`. Kräver macOS godkännande visas "Starta vid inloggning: godkänn i Systeminställningar…", som öppnar Inloggningsobjekt. Eftersom `KeepAlive` försvinner startar ett krascherat Bridge inte om automatiskt. Det är accepterat (se ADR-0001).
- `bridge/launchd/` är borttagen sedan appen verifierats. Headless-läget kan fortfarande köras från terminalen.

### Utanför Fas 3 (Bridge-appen)
- Riktig mikrofonförstärkning på Handset (`ES8311` PGA) och **Chirp**-volym inställd från Bridge.
- Inställningsfönster (SwiftUI eller AppKit); allt ryms i **Status Menu** och `config.toml`.
- Notarisering och distribution till andra användare.
- Smart-läge, Deep Sleep och IMU-väckning (fortfarande separata Fas 3-spår).
