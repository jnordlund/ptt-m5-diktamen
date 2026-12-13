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

} // namespace ptt
