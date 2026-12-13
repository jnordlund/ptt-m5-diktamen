#include "audio_metrics.h"

#include <algorithm>
#include <cmath>

namespace ptt {

namespace {

// Calibrated against physical M5Stack StickS3 MEMS mic:
// quiet room RMS ~0.026..0.034 (-31.7..-29.4 dBFS) -> 0.0;
// soft speech ~0.160 (-15.9 dBFS) -> ~0.50; normal/loud speech ~0.23..0.63 -> 0.65..1.0.
constexpr float kVuFloorDb = -28.0f;
constexpr float kVuCeilingDb = -4.0f;
constexpr float kVuAttackAlpha = 0.80f;
constexpr float kVuDecayFactor = 0.78f;

float clamp_unit(float v) {
    return std::max(0.0f, std::min(1.0f, v));
}

double sum_normalized_squares(const int16_t* samples, size_t sample_count) {
    double sum_sq = 0.0;
    for (size_t i = 0; i < sample_count; ++i) {
        const double norm = static_cast<double>(samples[i]) / 32768.0;
        sum_sq += norm * norm;
    }
    return sum_sq;
}

} // namespace

float vu_level_from_rms(float rms) {
    if (rms <= 1e-6f) {
        return 0.0f;
    }
    const float db = static_cast<float>(20.0 * std::log10(static_cast<double>(rms)));
    const float scaled = (db - kVuFloorDb) / (kVuCeilingDb - kVuFloorDb);
    return clamp_unit(scaled);
}

float compute_vu_level(const int16_t* samples, size_t sample_count) {
    if (samples == nullptr || sample_count == 0) {
        return 0.0f;
    }
    const double sum_sq = sum_normalized_squares(samples, sample_count);
    const float rms = static_cast<float>(std::sqrt(sum_sq / static_cast<double>(sample_count)));
    return vu_level_from_rms(rms);
}

float VuMeter::update(float target_level) {
    const float clamped = clamp_unit(target_level);
    if (clamped >= level_) {
        level_ = level_ + kVuAttackAlpha * (clamped - level_);
    } else {
        level_ = std::max(clamped, level_ * kVuDecayFactor);
        if (level_ < 0.01f) {
            level_ = 0.0f;
        }
    }
    return level_;
}

void SessionRmsTracker::reset() {
    sum_sq_ = 0.0;
    sample_count_ = 0;
}

float SessionRmsTracker::add_samples(const int16_t* samples, size_t sample_count) {
    if (samples == nullptr || sample_count == 0) {
        return 0.0f;
    }
    const double chunk_sum_sq = sum_normalized_squares(samples, sample_count);
    sum_sq_ += chunk_sum_sq;
    sample_count_ += sample_count;
    return static_cast<float>(std::sqrt(chunk_sum_sq / static_cast<double>(sample_count)));
}

float SessionRmsTracker::rms() const {
    if (sample_count_ == 0) {
        return 0.0f;
    }
    return static_cast<float>(std::sqrt(sum_sq_ / static_cast<double>(sample_count_)));
}

} // namespace ptt
