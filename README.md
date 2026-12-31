# PTT M5 Diktamen

Wireless push-to-talk dictation. Hold the button on an M5Stack StickS3 and speak, and the text appears at the cursor on your Mac. Transcription runs locally on Apple Metal.

![Talking to an AI agent: a "Bane" mask versus an M5Stack StickS3](docs/images/handset-vs-mask.webp)

## How it works

- **Handset** (`firmware/`): an M5Stack StickS3. It records while you hold `BtnA`, streams the audio over Wi-Fi/WebSocket, and shows the transcript on its screen.
- **Bridge** (`bridge/`): the macOS menu bar app `PTT Bridge.app`. It transcribes locally and pastes the text without clobbering your clipboard.

## Using the Handset

| Do this | What happens |
| --- | --- |
| **Hold `BtnA`** (front) | Records while you hold it, up to 120 s. Release it and the text is pasted at the cursor on your Mac. |
| **Press `BtnB`** (side) while recording | Cancels. Nothing is pasted. |
| **Click `BtnB`** when idle with the screen on | Presses `Return` on your Mac, for example to send the message you just dictated. |
| **Click `BtnB`** with the screen off | Only wakes the screen, so you can check battery and connection. |
| **Double-click `BtnB`** when idle | Turns the start and stop sounds off or on. |
| **Click the power button** (side) | Turns the Handset on, or restarts it. Double-click turns it off. |

The Bridge also defaults to 120 seconds. If your `~/.config/ptt-m5-diktamen/config.toml` sets `max_duration_s = 60`, change it to `max_duration_s = 120` and reconnect the Handset to use the full two minutes. The Bridge discards audio beyond your configured limit.

The dot at the top of the screen shows the connection to the Bridge: green is ready, yellow is connecting, red is offline.

The screen dims after 5 s and turns off after 30 s. On battery, the Handset goes into deep sleep after 20 min without a button press unless a recording is pending. Press `BtnA` or `BtnB` to wake it. That press only wakes it, so wait about 2 s for `READY` and then hold `BtnA` to talk.

## If Wi-Fi drops

Keep talking. The Handset holds one Dictation Session (up to 120 seconds) in RAM and keeps recording through a disconnect. It automatically retries if the Bridge reconnects within 10 seconds of release. After that, look for **SAVED**, place the cursor, then press **A** to send or **B** to discard. If the display is off, the first press wakes it. Keep the Handset powered on until delivery.

Update both the Handset and Bridge for automatic recovery after a lost reply. If **Check Mac first** appears, the text may already have been pasted. Check before resending.

## Install the Bridge

You need a Mac with Apple silicon and macOS 13 or later.

1. Download [**PTT_Bridge-latest.dmg**](https://github.com/jnordlund/ptt-m5-diktamen/releases/latest/download/PTT_Bridge-latest.dmg), open it and drag **PTT Bridge** to **Applications**. The link always points to the newest [release](https://github.com/jnordlund/ptt-m5-diktamen/releases).
2. Download a model, such as [`pianissimo-sv-Q8_0.gguf`](https://huggingface.co/KlangAI/pianissimo-sv-gguf/resolve/main/pianissimo-sv-Q8_0.gguf) (740 MB).
3. Open **PTT Bridge**. In its menu bar menu, choose **Model → Choose File…** and pick the model file. Until then the menu says that the Bridge could not start.
4. Choose **⚠ Grant Accessibility Access…** in the menu and turn on **PTT Bridge**. Pasting needs it.

To build the app from source instead, see [`bridge/macos/README.md`](bridge/macos/README.md).

### Choosing a model

Parakeet models are recommended, such as Pianissimo (`pianissimo-sv-Q8_0.gguf`), because they are faster than Whisper models. Whisper models such as KB-Whisper (`kb-whisper-*-q5_0.bin`) also work. You can switch models from the menu bar at any time.

## Set up the Handset

Wi-Fi settings are compiled into the firmware, so fill them in before you flash. To change network later, edit the file and flash again.

### 1. Configure Wi-Fi

```bash
git clone https://github.com/jnordlund/ptt-m5-diktamen.git
cd ptt-m5-diktamen
cp firmware/include/secrets.example.h firmware/include/secrets.h
```

Edit `firmware/include/secrets.h`:

- **`kWifiNetworks`**: name and password for one to three networks, such as your home Wi-Fi and a phone hotspot. Delete the lines you do not use. The StickS3 only supports 2.4 GHz Wi-Fi, and your Mac must be on the same local network.
- **`kBridgeAuthToken`**: choose **Copy Auth Token** in the Bridge menu and paste it here.
- **`kFallbackBridgeHost`** (optional): your Mac's IP address, if the Handset cannot find the Bridge by itself.

`secrets.h` is ignored by Git. Do not share a firmware file you have built, because it contains your Wi-Fi password and token.

### 2. Flash the firmware

Install [PlatformIO](https://platformio.org/) once with `brew install platformio`. Connect the StickS3 with a USB-C data cable and run:

```bash
cd firmware
pio run -e m5stack-sticks3 -t upload
```

The first build takes a while because it downloads the toolchain and rebuilds the ESP32 libraries. When the upload is done, the Handset restarts and shows `READY` once it has found the Bridge.

If the upload cannot find or connect to the device, hold the power button for about 2 s until the green LED blinks, release it, and run the command again. Click the power button afterwards to start the Handset.

To see the log, run `pio device monitor`.

## More documentation

- Bridge details, signing and releases: [`bridge/macos/README.md`](bridge/macos/README.md)
- Full specification: [`spec.md`](spec.md)
- Terms: [`GLOSSARY.md`](GLOSSARY.md) · Decisions: [`docs/adr/`](docs/adr/)
