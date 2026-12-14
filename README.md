# PTT M5 Diktamen

Wireless push-to-talk dictation. Hold the button on an M5Stack StickS3 and speak, and the text appears at the cursor on your Mac. Transcription runs locally on Apple Metal.

![Talking to an AI agent: a "Bane" mask versus an M5Stack StickS3](docs/images/handset-vs-mask.webp)

## How it works

- **Handset** (`firmware/`): an M5Stack StickS3. It records while you hold `BtnA`, streams the audio over Wi-Fi/WebSocket, and shows the transcript on its screen.
- **Bridge** (`bridge/`): the macOS menu bar app `PTT Bridge.app`. It transcribes locally and pastes the text without clobbering your clipboard.

## Choosing a model

Parakeet models are recommended, such as Pianissimo (`pianissimo-sv-Q8_0.gguf`), because they are faster than Whisper models. Whisper models such as KB-Whisper (`kb-whisper-*-q5_0.bin`) also work and can be selected from the menu bar.

## Getting started

- Install the Bridge: [`bridge/macos/README.md`](bridge/macos/README.md)
- Full specification (Swedish): [`spec.md`](spec.md)
- Terms: [`GLOSSARY.md`](GLOSSARY.md) · Decisions: [`docs/adr/`](docs/adr/)
