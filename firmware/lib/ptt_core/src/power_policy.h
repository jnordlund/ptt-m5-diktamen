#pragma once

#include <cstddef>
#include <cstdint>

namespace ptt {

enum class WifiPowerMode {
    Active,
    MinModemSleep,
};

// Enables ESP32-S3 WIFI_PS_MIN_MODEM during stable idle standby and wakes
// immediately to WIFI_PS_NONE during Dictation Sessions and reconnects.
class WifiPowerPolicy {
public:
    explicit WifiPowerPolicy(uint32_t idle_grace_ms = 2000);

    WifiPowerMode evaluate(bool wifi_connected, bool idle_ready, uint32_t now_ms);

private:
    uint32_t idle_grace_ms_;
    bool tracking_idle_ = false;
    uint32_t idle_since_ms_ = 0;
};

// Accumulates normalized RMS (matching Bridge's compute_rms) across PCM chunks.
class SessionRmsTracker {
public:
    void reset();
    void add_samples(const int16_t* samples, size_t sample_count);

    float rms() const;
    size_t sample_count() const { return sample_count_; }

private:
    double sum_sq_ = 0.0;
    size_t sample_count_ = 0;
};

} // namespace ptt
