# PTT M5 Diktamen

Wireless push-to-talk dictation system connecting an M5Stack StickS3 to a local macOS transcription daemon running Klang Pianissimo.

## Language

**Handset**:
The physical M5Stack StickS3 push-to-talk device held by the user to capture speech and display feedback.
_Avoid_: Stick, M5, Client, Microphone

**Bridge**:
The local macOS background process that receives audio from the **Handset**, transcribes Swedish speech locally, and pastes the result into the active application.
_Avoid_: Server, Daemon, Mac app, Mac-brygga

**Dictation Session**:
A single push-to-talk recording lifecycle from button press to pasted transcript or cancellation.
_Avoid_: Recording, Utterance, Request

**Chirp**:
A short audio tone played through the **Handset** speaker to confirm recording start, end, or cancellation.
_Avoid_: Beep, Sound effect, Tone
