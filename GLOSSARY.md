# PTT M5 Diktamen

Wireless push-to-talk dictation system connecting an M5Stack StickS3 to a local macOS transcription daemon running Klang Pianissimo.

## Language

**Handset**:
The physical M5Stack StickS3 push-to-talk device held by the user to capture speech and display feedback.
_Avoid_: Stick, M5, Client, Microphone

**Bridge**:
The local macOS process that receives audio from the **Handset**, transcribes Swedish speech locally, and pastes the result into the active application. From Phase 3 it runs as the menu bar app `PTT Bridge.app` (see **Status Menu**); `--headless` runs it without UI.
_Avoid_: Server, Daemon, Mac app, Mac-brygga

**Dictation Session**:
A single push-to-talk recording lifecycle from button press to pasted transcript or cancellation.
_Avoid_: Recording, Utterance, Request

**Chirp**:
A short audio tone played through the **Handset** speaker to confirm recording start, end, or cancellation.
_Avoid_: Beep, Sound effect, Tone

**Status Menu**:
The **Bridge**'s macOS menu bar icon and drop-down menu showing connection, battery and model status, and holding the user-facing settings.
_Avoid_: Tray, Menu bar GUI, Settings window, Mac app

**Input Gain**:
Software amplification the **Bridge** applies to a **Dictation Session**'s audio after the **Silence Gate** and before transcription (`off`, fixed dB steps, or `auto` peak normalization).
_Avoid_: Volume, Mic gain (reserved for future hardware gain on the **Handset**), Boost

**Silence Gate**:
The **Bridge** check that rejects a **Dictation Session** as `empty`/`silence` when the unamplified clip's RMS is below `min_rms`; shown as "Känslighet" in the **Status Menu**.
_Avoid_: VAD, Noise gate, Threshold filter
