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

} // namespace ptt
