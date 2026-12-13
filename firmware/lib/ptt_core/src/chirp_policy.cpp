#include "chirp_policy.h"

namespace ptt {

namespace {

constexpr uint16_t kMaxDrainPolls = 500;
constexpr uint16_t kSpeakerDmaTailMs = 4;

template <typename BusyFn>
uint16_t wait_until_drained(HalfDuplexCodec& codec, BusyFn is_busy) {
    uint16_t waited_ms = 0;
    while (waited_ms < kMaxDrainPolls && is_busy()) {
        codec.delay_ms(1);
        ++waited_ms;
    }
    return waited_ms;
}

} // namespace

uint8_t clamp_chirp_volume(uint8_t requested_volume) {
    return (requested_volume > kMaxBatterySafeChirpVolume)
               ? kMaxBatterySafeChirpVolume
               : requested_volume;
}

std::vector<ChirpStep> chirp_pattern(ChirpKind kind) {
    switch (kind) {
        case ChirpKind::Start:
            return {{880, 35}};
        case ChirpKind::Stop:
            return {{660, 30}};
        case ChirpKind::Cancel:
            return {{660, 35}, {440, 45}};
        case ChirpKind::Error:
            return {{520, 45}, {0, 35}, {520, 45}};
        case ChirpKind::None:
            return {};
    }
    return {};
}

HalfDuplexArbiter::HalfDuplexArbiter(HalfDuplexCodec& codec, uint8_t volume)
    : codec_(codec), volume_(clamp_chirp_volume(volume)) {}

void HalfDuplexArbiter::ensure_idle() {
    drain_and_end_mic();
    drain_and_end_speaker();
}

bool HalfDuplexArbiter::enter_mic_mode() {
    drain_and_end_speaker();
    if (codec_.is_mic_running()) {
        return true;
    }
    return codec_.mic_begin();
}

void HalfDuplexArbiter::exit_mic_mode() {
    drain_and_end_mic();
}

void HalfDuplexArbiter::play_chirp(ChirpKind kind, bool muted) {
    if (muted || kind == ChirpKind::None) {
        drain_and_end_speaker();
        return;
    }

    const auto steps = chirp_pattern(kind);
    if (steps.empty()) {
        drain_and_end_speaker();
        return;
    }

    drain_and_end_mic();

    if (!codec_.is_speaker_running()) {
        if (!codec_.speaker_begin()) {
            return;
        }
    }

    codec_.speaker_set_volume(volume_);

    for (const auto& step : steps) {
        if (step.frequency_hz == 0) {
            if (step.duration_ms > 0) {
                codec_.delay_ms(step.duration_ms);
            }
            continue;
        }
        codec_.speaker_tone(step.frequency_hz, step.duration_ms);
        const uint16_t drained_ms =
            wait_until_drained(codec_, [this]() { return codec_.is_speaker_playing(); });
        // M5Unified clears isPlaying() once samples are copied to the I2S TX FIFO,
        // so wait out the remaining acoustic duration before advancing or cutting PA power.
        if (drained_ms < step.duration_ms) {
            codec_.delay_ms(static_cast<uint16_t>(step.duration_ms - drained_ms));
        }
    }

    codec_.delay_ms(kSpeakerDmaTailMs);
    drain_and_end_speaker();
}

bool HalfDuplexArbiter::play_start_chirp_and_enter_mic(bool muted) {
    play_chirp(ChirpKind::Start, muted);
    return enter_mic_mode();
}

void HalfDuplexArbiter::drain_and_end_mic() {
    wait_until_drained(codec_, [this]() { return codec_.is_mic_recording(); });
    if (codec_.is_mic_running()) {
        codec_.mic_end();
    }
}

void HalfDuplexArbiter::drain_and_end_speaker() {
    wait_until_drained(codec_, [this]() { return codec_.is_speaker_playing(); });
    if (codec_.is_speaker_running()) {
        codec_.speaker_end();
    }
}

} // namespace ptt
