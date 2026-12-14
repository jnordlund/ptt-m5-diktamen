# PTT M5 Diktamen

Wireless push-to-talk dictation. Hold the button on an M5Stack StickS3 and speak, and the text appears at the cursor on your Mac. Transcription runs locally on Apple Metal.

![Talking to an AI agent: a "Bane" mask versus an M5Stack StickS3](docs/images/handset-vs-mask.webp)

## How it works

- **Handset** (`firmware/`): an M5Stack StickS3. It records while you hold `BtnA`, streams the audio over Wi-Fi/WebSocket, and shows the transcript on its screen.
- **Bridge** (`bridge/`): the macOS menu bar app `PTT Bridge.app`. It transcribes locally, for example with Pianissimo or KB-Whisper, and pastes the text without clobbering your clipboard.

## Getting started

- Install the Bridge: [`bridge/macos/README.md`](bridge/macos/README.md)
- Full specification (Swedish): [`spec.md`](spec.md)
- Terms: [`GLOSSARY.md`](GLOSSARY.md) · Decisions: [`docs/adr/`](docs/adr/)
