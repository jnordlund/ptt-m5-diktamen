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
The **Bridge** check that rejects a **Dictation Session** as `empty`/`silence` when the unamplified clip's RMS is below `min_rms`; shown as "Sensitivity" in the **Status Menu**.
_Avoid_: VAD, Noise gate, Threshold filter

**Model**:
The local speech-to-text model file the **Bridge** transcribes with; exactly one serves **Dictation Sessions** at a time.
_Avoid_: Engine, Transcriber (a code type), Weights

**Model Swap**:
Replacing the serving **Model** with another while the **Bridge** keeps running; the old **Model** serves until the new one is loaded, and a **Dictation Session** keeps the **Model** it started with.
_Avoid_: Hot reload (reserved for re-reading `config.toml`), Restart, Model reload

**Vocabulary**:
The user's list of terms (names, jargon) that the **Model** is asked to favour, in priority order; ignored for a **Model** that does not support it. Shown as "Vocabulary" in the **Status Menu**.
_Avoid_: Dictionary, Glossary (this file), Hotwords, Prompt

**Pause**:
A **Bridge** state in which the **Handset** cannot reach it and no new **Dictation Session** can start, while the **Bridge** keeps running with its **Model** loaded; lasts until lifted or the **Bridge** restarts. Shown as "Pause Dictation" in the **Status Menu**.
_Avoid_: Mute, Disable, Standby, Sleep (reserved for the **Handset**'s power saving), Offline (what the **Handset** shows, not the **Bridge** state)
