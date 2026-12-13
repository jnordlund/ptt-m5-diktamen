# M5Stack StickS3 – Trådlös Push-to-Talk (Specifikation)

## 1. Översikt & Mål
Bygga en dedikerad, trådlös "walkie-talkie" för röstdiktering med en **M5Stack StickS3** och en **MacBook (Apple Silicon)**. 

Användaren håller inne en fysisk knapp på StickS3 och pratar på **svenska eller engelska**. Ljudet spelas omedelbart in i enhetens PSRAM och strömmas över Wi-Fi till en lättviktig **Mac-brygga** som kör en förvärmd lokal tal-till-text-modell direkt i RAM, klistrar in texten vid markören utan att förstöra användarens urklipp, och skickar tillbaka den transkriberade texten som kvittens på StickS3:s skärm.

### Designprinciper
- **Zero-Loss Start:** Inspelning till StickS3:s 8 MB PSRAM startar inom millisekunder vid knapptryck – även om Wi-Fi håller på att vakna tappas aldrig första stavelsen.
- **Ultralåg latens:** Ingen omväg via virtuella ljudkort eller realtidsuppspelning. Buffrat ljud skickas i full nätverkshastighet och transkriberas direkt i RAM med **Klang Pianissimo** på Apple Silicon (~50–150 ms efter släppt knapp).
- **Noll konfiguration av IP-adresser:** Automatisk upptäckt på lokala nätverket via Bonjour / mDNS (`m5ptt.local`).
- **Tydlig fysisk feedback:** Korta walkie-talkie-*chirps*, live ljudnivåmätare (VU-meter) och textkvittens på skärmen.

---

## 2. Hårdvara & Miljö

### Klient: M5Stack StickS3 (Modell K150)
| Komponent | Specifikation | Notering för implementation |
| :--- | :--- | :--- |
| **SoC** | `ESP32-S3-PICO-1-N8R8` | Dual-core LX7 @ 240 MHz, 2.4 GHz Wi-Fi |
| **Minne** | 8 MB Flash + **8 MB PSRAM** | 8 MB PSRAM rymmer >4 min okomprimerat 16 kHz mono PCM |
| **Mikrofon & Codec** | MEMS-mick (~65 dB SNR) + `ES8311` | I2C `0x18`, I2S på `GPIO 14–18` (delas mellan mick & högtalare) |
| **Högtalare & Förstärkare** | 8Ω 1W högtalare + `AW8737` | Amp styrs via `M5PM1` (`PYG3`). **Max 70 % volym på batteri** för att undvika brownout |
| **Skärm** | 1.14" IPS LCD (`135 × 240`, `ST7789P3`) | Hanteras via `M5Unified` / `M5GFX` |
| **Knappar** | `BtnA` (`GPIO 11`, fram), `BtnB` (`GPIO 12`, sida) | Båda ligger på RTC-kapabla GPIO-pinnar på ESP32-S3 och kan väcka enheten ur sleep |
| **IMU** | `BMI270` 6-axlig rörelsesensor | Interrupt via `M5PM1` (`PYG4` -> `GPIO 13`), möjliggör *lyft-för-att-väcka* |
| **Batteri & PMIC** | 250 mAh LiPo + `M5PM1` | Kräver aktiv strömsparstrategi när USB-C inte är inkopplad |

### Värddator: MacBook
- **Hårdvara:** Apple M5, 24 GB Unified Memory.
- **OS:** macOS (kräver endast *Tillgänglighet / Accessibility*-behörighet för att kunna simulera `Cmd + V`).

---

## 3. Systemarkitektur (Väg 2 – Direkt i RAM)

```mermaid
sequenceDiagram
    participant U as Användare
    participant S3 as M5Stack StickS3 (PSRAM + Wi-Fi)
    participant MB as Mac-brygga (WebSocket + Klang Pianissimo)
    participant OS as Aktivt fönster i macOS

    U->>S3: Håller inne Knapp A (eller B)
    S3->>S3: Spelar kort "chirp" -> startar Mic DMA till 8 MB PSRAM (Core 1)
    S3->>MB: WS Connect (om ej uppkopplad) + JSON {"type": "start", "mode": "dictate"}
    loop Medan knappen hålls inne
        S3->>MB: Binära PCM-paket (16 kHz, 16-bit mono, spolar ikapp ur PSRAM i maxfart)
        S3->>S3: Ritar röd "ON AIR" + live VU-meter på skärmen
    end
    U->>S3: Släpper knappen
    S3->>S3: Stoppar mick, spelar kort "over"-klick, visar "Transkriberar..."
    S3->>MB: JSON {"type": "stop"}
    MB->>MB: Tystnads-/VAD-koll -> Transkriberar buffert med varm Klang Pianissimo i RAM
    MB->>OS: Sparar urklipp -> skriver text -> skickar Cmd+V -> återställer urklipp
    MB->>S3: JSON {"type": "result", "text": "...", "latency_ms": 85}
    S3->>S3: Visar utskriven text + grön status i 4 sek
```

---

## 4. Nätverks- & Kommunikationsprotokoll

### Upptäckt (Zero-Config)
- **Bonjour / mDNS:** Mac-bryggan annonserar tjänsten `_m5ptt._tcp.local.` på port `8765` (och svarar på värdnamnet/mDNS-uppslaget).
- Fallback: Möjlighet att ange fast IP i en `secrets.h` om man kör på gästnätverk där mDNS är blockerat.

### Transport: WebSocket (`ws://<host>:8765/ws`)
WebSocket över TCP (med `TCP_NODELAY`) väljs framför rå UDP eftersom:
1. Ljud som buffrats i PSRAM under Wi-Fi-uppvaknande kan skickas ikapp i en obruten burst utan tappade paket.
2. Samma anslutning bär både binära ljudramar och dubbelriktade JSON-kontrollmeddelanden (start/stop/cancel/resultat).

### Ljudformat
- **Sample rate:** `16 000 Hz` (native input för Klang Pianissimo / FastConformer-TDT – ingen omsampling behövs på Macen).
- **Format:** `16-bit signed integer PCM (LE)`, Mono (`32 KB/sekund`).
- **Chunk-storlek:** `1024 samples` (`2048 bytes` = 64 ms ljud per WebSocket binary frame).

### Meddelandeschema (JSON + Binary)
- **StickS3 -> Mac (Text):**
  - Starta session:
    ```json
    {"type": "start", "session_id": 42, "mode": "dictate", "sample_rate": 16000, "battery_pct": 84}
    ```
    *(`mode`: `"dictate"` för Knapp A, `"smart"` för Knapp B)*
  - Avsluta & transkribera:
    ```json
    {"type": "stop", "session_id": 42}
    ```
  - Avbryt utan att klistra in:
    ```json
    {"type": "cancel", "session_id": 42}
    ```
- **StickS3 -> Mac (Binary):** Råa `int16` PCM-bytes för aktiv session.
- **Mac -> StickS3 (Text):**
  - Redo / Status vid anslutning:
    ```json
    {"type": "hello", "model": "klang-pianissimo", "ready": true}
    ```
  - Färdig transkribering:
    ```json
    {"type": "result", "session_id": 42, "text": "Vi kör på väg två.", "latency_ms": 85}
    ```
  - Tomt / ignorerat klipp eller fel:
    ```json
    {"type": "empty", "session_id": 42, "reason": "silence"}
    ```

---

## 5. StickS3 Firmware-specifikation

### Utvecklingsmiljö
- **Byggsystem:** PlatformIO (`espressif32`, Arduino-ramverk med PSRAM aktiverat).
- **Bibliotek:** `M5Unified`, `M5GFX`, `Links2004/arduinoWebSockets` (eller ESP-IDF `esp_websocket_client`), `ESPmDNS`.

### Trådmodell (Dual-Core ESP32-S3)
- **Core 1 (Realtid & UI):**
  - Läser `BtnA` och `BtnB` med minimal latens.
  - Sköter växling mellan `M5.Speaker` och `M5.Mic` (half-duplex så `ES8311` I2S-bussen aldrig krockar: alltid `M5.Speaker.end()` före `M5.Mic.begin()` och tvärtom).
  - Spelar in DMA-buffertar från `M5.Mic` direkt in i en **4 MB cirkulär ringbuffert i PSRAM** (~2 minuters buffertmarginal).
  - Beräknar RMS-amplitud för live VU-meter och uppdaterar skärmen i ~30 FPS.
- **Core 0 (Wi-Fi & WebSocket):**
  - Håller uppe Wi-Fi, mDNS-uppslag och WebSocket-klienten.
  - Tömmer PSRAM-ringbufferten och skickar binära paket till Macen så snabbt förbindelsen tillåter.

### Interaktion & UX på StickS3

| Input | Funktion | Ljud & Skärm |
| :--- | :--- | :--- |
| **Håll inne `BtnA` (fram)** | **Standarddiktering** (SV/EN auto) | Kort stigande *chirp* -> Röd **ON AIR**-ram, tidräknare & live vågform |
| **Håll inne `BtnB` (sida)** | **Smart-läge** (konfigurerbart: t.ex. AI-städning, översätt till engelska, eller fast språk) | Kort dubbel-*chirp* -> Blå **SMART**-ram & live vågform |
| **Klicka på motsatt knapp under inspelning** | **Avbryt (`cancel`)** pågående diktering | Fallande "avbruten"-ton -> Gul `"Avbruten"` i 1 sek, inget klistras in |
| **Släpp aktiv knapp** | **Skicka & transkribera** | Litet diskret *"over"*-klick -> `"Transkriberar..."` -> Grön vy med utskriven text i 4 sek |
| **Dubbelklick `BtnB` (i vila)** | Växla ljudfeedback **På / Tyst läge** | Visar ljudikon På/Av på skärmen |

### Batteri- & Strömsparstrategi (250 mAh)
1. **Aktiv (0–15 sek efter interaktion):** Skärm tänd, WebSocket öppen, 0 ms starttid.
2. **Skrivbords-standby (15 sek – 10 min):** Skärmens backlight stängs av, Wi-Fi går ner i `WIFI_PS_MIN_MODEM` (Modem Sleep). Drar lite ström men behåller Wi-Fi-länken; inspelning och sändning startar på <30 ms. *(Om USB-C sitter i stannar enheten i detta läge istället för att sova djupare).*
3. **Djupare vila (>10 min på batteri):** Light/Deep Sleep med GPIO-väckning på `BtnA` (`GPIO 11`) och `BtnB` (`GPIO 12`). Vid knapptryck startar PSRAM-inspelningen direkt vid uppvaknande medan Wi-Fi återansluter i bakgrunden.
4. *(Fas 3-bonus – "Pick-up to Wake"):* Konfigurera `BMI270` IMU-interrupt via `M5PM1` så att StickS3 för-väcker Wi-Fi redan när du lyfter upp den från skrivbordet, innan tummen ens tryckt på knappen.

---

## 6. Mac-brygga (Specifikation)

### Teknikstack
- **Språk & Paketstyrning:** Python 3.12+ med `uv` (alternativt Rust med `transcribe-cpp`-craten).
- **Server & Nätverk:** `websockets` / `aiohttp` + `zeroconf` (för mDNS `_m5ptt._tcp.local.`).
- **Inferensmotor:** **`handy-computer/transcribe.cpp`** (`ggml` med **Apple Metal GPU-acceleration**) via dess officiella Python-/C-API (`include/transcribe.h` / `bindings/python`). Ingen PyTorch, NeMo eller MLX behövs.
- **macOS-integration:** `pyobjc-framework-Quartz` & `pyobjc-framework-Cocoa` (för `CGEvent` tangentbordssimulering och `NSPasteboard`).

### Transkriberingsmodell: Klang Pianissimo (`pianissimo-sv-Q8_0.gguf`)
Bryggan laddar direkt den befintliga GGUF-modellen från hårddisken (noll nätverksanrop eller konverteringar):

- **Sökväg på disk:**
  ```toml
  model_path = "/Users/jnordlund/Library/Application Support/com.pais.handy/models/pianissimo-sv-Q8_0.gguf"
  language = "sv"
  ```
- **Format & Arkitektur:** `Q8_0`-kvantiserad GGUF (~740 MB) av Klang AI:s **Pianissimo** (~600M FastConformer-TDT / Parakeet v3-arkitektur), byggd för `transcribe.cpp` (`ggml`).
- **Egenskaper:**
  - Körs direkt på Apple M5 GPU via `ggml-metal`.
  - Producerar direkt färdigformaterad text med stor bokstav och skiljetecken.
  - Betydligt snabbare än autoregressiva Whisper-modeller och utan Whispers klassiska tystnadshallucinationer.
  - Förväntad svarstid på Apple M5: **~40–100 ms** för ett normalt uttalande.
- **Förvärmning & Direkt-i-RAM:** `transcribe.cpp`-kontexten initieras en gång vid uppstart och varmkörs med `0.5 s` tystnad. Ljudbufferten (`16 kHz` PCM `float32`, konverterad i minnet från StickS3:s `int16`-ström) skickas direkt in i C-API:t utan temporära WAV-filer på disk.

### Tystnadsskydd
Även om FastConformer-TDT/Pianissimo är mycket mer motståndskraftig mot tystnadshallucinationer än Whisper kontrollerar bryggan innan inferens:
1. **Minimilängd:** Klipp kortare än `250 ms` ignoreras (oavsiktliga knapptryck).
2. **Energi / VAD:** Om RMS-energin visar att ingen pratade returneras `{"type": "empty", "reason": "silence"}` direkt utan att klistra in något.

### Urklippsbevarande Inklistring (Clipboard-Safe Paste)
För att klistra in text omedelbart i valfri app (VS Code, Terminal, Slack, webbläsare) utan att skriva tecken-för-tecken och utan att sabba användarens urklipp:
1. Läs och spara samtliga items/typer på `NSPasteboard.generalPasteboard()` (så även kopierade bilder/rik text bevaras).
2. Skriv den transkriberade strängen till `NSPasteboard` (med valfritt mellanslag i slutet om man dikterar flera meningar i rad).
3. Posta `Cmd + V` key-down / key-up via `Quartz.CGEventCreateKeyboardEvent`.
4. Vänta `150 ms` så mål-appen hinner läsa urklippet och återställ sedan det ursprungliga `NSPasteboard`-innehållet.

### Smart-läge (`BtnB`)
Konfigurerbart beteende i `config.toml` när användaren håller inne sidoknappen (`mode = "smart"`), t.ex. ett av följande:
- **Klistra in + skicka (`Enter`):** Perfekt när man pratar direkt med AI-agenter, terminalen eller chattfönster (prata -> släpp -> klistrar in och skickar direkt!).
- **LLM-städning / Översättning:** Skicka Pianissimo-transkriberingen genom en snabb lokal eller valfri LLM-endpoint för att t.ex. översätta till ren engelska, ta bort utfyllnadsord eller formatera om texten.

---

## 7. Föreslagen Projektstruktur

```text
m5stack/
├── spec.md                  # Denna specifikation
├── bridge/                  # Mac-bryggan (Python + uv + Klang Pianissimo)
│   ├── pyproject.toml
│   ├── config.toml          # Sökväg till lokal Pianissimo-modell, Smart-knappens beteende
│   └── src/m5ptt_bridge/
│       ├── server.py        # WebSocket-server + Bonjour/mDNS (_m5ptt._tcp.local.)
│       ├── transcriber.py   # Förvärmd lokal Klang Pianissimo + tystnadsfilter
│       └── paster.py        # Urklippsbevarande Cmd+V via macOS Quartz/Cocoa
└── firmware/                # M5Stack StickS3 firmware (PlatformIO)
    ├── platformio.ini       # ESP32-S3-PICO-1-N8R8 med 8 MB PSRAM
    ├── include/
    │   └── config.h         # Wi-Fi SSID/lösenord (gitignored secrets.h) & buffertstorlek
    └── src/
        ├── main.cpp         # Tillståndsmaskin, knappar & strömspar
        ├── audio.cpp        # ES8311 Mic/Speaker växling, chirps & PSRAM-ringbuffert
        ├── net.cpp          # Wi-Fi, mDNS-uppslag & WebSocket-klient (Core 0)
        └── ui.cpp           # 135x240 skärm-UI: ON AIR, VU-meter, textkvittens, batteri
```

---

## 8. Implementationsplan (Faser)

### Fas 1: End-to-End MVP (Första fungerande walkie-talkie!)
1. Sätta upp `bridge/` med `transcribe.cpp` (Metal), mDNS-annonsering, WebSocket-mottagare, förvärmd `pianissimo-sv-Q8_0.gguf` och urklippsbevarande inklistring.
2. Sätta upp `firmware/` i PlatformIO för StickS3: Wi-Fi + mDNS, `BtnA` push-to-talk, `M5.Mic` -> PSRAM-ringbuffert -> WebSocket, samt enkel skärmstatus + textkvittens tillbaka på skärmen.
3. Verifiera med StickS3 över USB/Wi-Fi att diktering klistras in vid markören på <200 ms.

### Fas 2: Walkie-Talkie-känsla & UX-polish
1. Half-duplex ljud-*chirps* via `M5.Speaker` (med <= 70 % volymspärr på batteri) + dubbelklick på `BtnB` för tyst läge.
2. Snyggt `135 × 240`-gränssnitt med mjuk VU-meter, batteriindikator, Wi-Fi/Mac-kopplingsstatus och ordbrytning på textkvittensen.
3. Avbryt-funktion (tryck på den andra knappen under inspelning) och VAD/tystnadsfilter i bryggan.

### Fas 3: Smart-knapp & Batterioptimering
1. Koppla `BtnB` (`mode = "smart"`), t.ex. *"Prata svenska -> klistra in på engelska"* eller *"Klistra in + tryck Enter"*.
2. Skärmsläckning + Wi-Fi Modem Sleep vid inaktivitet, Light/Deep Sleep med GPIO-väckning (`GPIO 11/12`), samt valfri *lyft-för-att-väcka* via `BMI270` IMU.
