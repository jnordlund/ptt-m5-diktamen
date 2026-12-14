#include "power_policy.h"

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

bool allow_light_sleep(const LightSleepInputs& in) {
    return !in.screen_awake && !in.audio_active && in.session_quiescent && !in.external_power;
}

RadioSleepPolicy::RadioSleepPolicy(uint32_t sleep_after_idle_ms)
    : sleep_after_idle_ms_(sleep_after_idle_ms) {}

void RadioSleepPolicy::on_activity(uint32_t now_ms) {
    last_activity_ms_ = now_ms;
}

bool RadioSleepPolicy::should_sleep(bool quiescent, uint32_t now_ms) const {
    return quiescent &&
           static_cast<uint32_t>(now_ms - last_activity_ms_) >= sleep_after_idle_ms_;
}

ReconnectBackoff::ReconnectBackoff(uint32_t initial_ms, uint32_t max_ms)
    : initial_ms_(initial_ms),
      max_ms_(max_ms < initial_ms ? initial_ms : max_ms),
      current_ms_(initial_ms) {}

uint32_t ReconnectBackoff::next_delay_ms() {
    const uint32_t delay = current_ms_;
    current_ms_ = (current_ms_ > max_ms_ / 2U) ? max_ms_ : current_ms_ * 2U;
    return delay;
}

void ReconnectBackoff::reset() {
    current_ms_ = initial_ms_;
}

} // namespace ptt
