#pragma once

#include <cstddef>
#include <cstdint>

namespace ptt {

// Converts a normalized [0.0, 1.0+] RMS value to a perceptually scaled [0.0, 1.0] VU level.
float vu_level_from_rms(float rms);

// Computes a perceptually scaled [0.0, 1.0] VU level directly from 16-bit PCM samples.
float compute_vu_level(const int16_t* samples, size_t sample_count);

// Smooths live VU-meter frames with fast attack and gentle release at ~30 FPS.
class VuMeter {
public:
    float update(float target_level);
    void reset() { level_ = 0.0f; }
    float level() const { return level_; }

private:
    float level_ = 0.0f;
};

// Accumulates normalized RMS (matching Bridge's compute_rms) across PCM chunks
// while returning each chunk's RMS in a single pass for the live VU-meter.
class SessionRmsTracker {
public:
    void reset();
    float add_samples(const int16_t* samples, size_t sample_count);

    float rms() const;
    size_t sample_count() const { return sample_count_; }

private:
    double sum_sq_ = 0.0;
    size_t sample_count_ = 0;
};

} // namespace ptt
