#pragma once

#include <cstdint>
#include <vector>

namespace ptt {

enum class ChirpKind {
    None,
    Start,
    Stop,
    Cancel,
    Error,
};

struct ChirpToneStep {
    uint16_t frequency_hz = 0; // 0 represents a silent gap between tones
    uint16_t duration_ms = 0;
};

inline constexpr uint8_t kDefaultChirpVolume = 140;
inline constexpr uint8_t kMaxBatterySafeChirpVolume = 178; // 70% battery-safe cap

uint8_t clamp_chirp_volume(uint8_t requested_volume);
std::vector<ChirpToneStep> chirp_pattern(ChirpKind kind);

// Strict half-duplex ES8311 codec boundary (Speaker and Mic share ES8311 I2S pins).
class HalfDuplexCodec {
public:
    virtual ~HalfDuplexCodec() = default;

    virtual bool is_mic_running() const = 0;
    virtual bool is_mic_recording() const = 0;
    virtual bool mic_begin() = 0;
    virtual void mic_end() = 0;

    virtual bool is_speaker_running() const = 0;
    virtual bool is_speaker_playing() const = 0;
    virtual bool speaker_begin() = 0;
    virtual void speaker_set_volume(uint8_t volume) = 0;
    virtual void speaker_tone(uint16_t frequency_hz, uint16_t duration_ms) = 0;
    virtual void speaker_end() = 0;

    virtual void delay_ms(uint16_t ms) = 0;
};

// Enforces strict half-duplex ES8311 switching and battery-safe Chirp playback.
class HalfDuplexArbiter {
public:
    explicit HalfDuplexArbiter(HalfDuplexCodec& codec,
                               uint8_t volume = kDefaultChirpVolume);

    void set_volume(uint8_t volume);
    uint8_t volume() const { return volume_; }

    // Ensures both Speaker (AW8737 PA) and Mic are drained and ended at idle.
    void ensure_idle();

    // Ensures Speaker is ended before starting Mic.
    bool enter_mic_mode();

    // Drains Mic recording and ends Mic cleanly.
    void exit_mic_mode();

    // Plays a Chirp half-duplex and always powers down Speaker afterwards.
    void play_chirp(ChirpKind kind, bool muted);

    // Start-Chirp (unless muted) -> Speaker.end() -> Mic.begin().
    bool play_start_chirp_and_enter_mic(bool muted);

    // Drain & Mic.end() -> Chirp (unless muted) -> Speaker.end().
    void exit_mic_and_play_chirp(ChirpKind kind, bool muted);

private:
    void drain_and_end_mic();
    void drain_and_end_speaker();

    HalfDuplexCodec& codec_;
    uint8_t volume_;
};

} // namespace ptt
