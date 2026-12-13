#include "power_policy.h"

#include <cmath>

namespace ptt {

WifiPowerPolicy::WifiPowerPolicy(uint32_t idle_grace_ms)
    : idle_grace_ms_(idle_grace_ms) {}

WifiPowerMode WifiPowerPolicy::evaluate(bool wifi_connected,
                                        bool idle_ready,
                                        uint32_t now_ms) {
    if (!wifi_connected || !idle_ready) {
        tracking_idle_ = false;
        return WifiPowerMode::Active;
    }

    if (!tracking_idle_) {
        tracking_idle_ = true;
        idle_since_ms_ = now_ms;
        return WifiPowerMode::Active;
    }

    if (static_cast<uint32_t>(now_ms - idle_since_ms_) >= idle_grace_ms_) {
        return WifiPowerMode::MinModemSleep;
    }
    return WifiPowerMode::Active;
}

void SessionRmsTracker::reset() {
    sum_sq_ = 0.0;
    sample_count_ = 0;
}

void SessionRmsTracker::add_samples(const int16_t* samples, size_t sample_count) {
    if (samples == nullptr || sample_count == 0) {
        return;
    }
    for (size_t i = 0; i < sample_count; ++i) {
        const double norm = static_cast<double>(samples[i]) / 32768.0;
        sum_sq_ += norm * norm;
    }
    sample_count_ += sample_count;
}

float SessionRmsTracker::rms() const {
    if (sample_count_ == 0) {
        return 0.0f;
    }
    return static_cast<float>(std::sqrt(sum_sq_ / static_cast<double>(sample_count_)));
}

} // namespace ptt
