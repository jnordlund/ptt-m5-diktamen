#pragma once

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

// Turns the Wi-Fi radio fully off after a long stretch without user activity, and back on
// at the next button press. Dictation still works from sleep: audio buffers in PSRAM
// while Wi-Fi and the Bridge link come back.
class RadioSleepPolicy {
public:
    explicit RadioSleepPolicy(uint32_t sleep_after_idle_ms);

    void on_activity(uint32_t now_ms);
    // quiescent: no Dictation Session, result, or queued control message in flight.
    bool should_sleep(bool quiescent, uint32_t now_ms) const;

private:
    uint32_t sleep_after_idle_ms_;
    uint32_t last_activity_ms_ = 0;
};

// Exponential retry delay for Wi-Fi reconnects and Bridge rediscovery, so an absent
// network or sleeping Bridge does not keep the radio busy every couple of seconds.
// Delays double from initial_ms up to max_ms; reset() after a successful connect
// (or a user button press) restores the fast initial cadence.
class ReconnectBackoff {
public:
    ReconnectBackoff(uint32_t initial_ms, uint32_t max_ms);

    // Returns the delay to wait before the next attempt and advances the schedule.
    uint32_t next_delay_ms();
    void reset();

private:
    uint32_t initial_ms_;
    uint32_t max_ms_;
    uint32_t current_ms_;
};

} // namespace ptt
