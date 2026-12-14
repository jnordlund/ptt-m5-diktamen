#pragma once

#include <esp_pm.h>

#include "power_policy.h"

namespace ptt {

// Owns ESP-IDF power management: dynamic frequency scaling down to XTAL (40 MHz) plus
// automatic light sleep in FreeRTOS idle. Holds CPU/APB-max and no-light-sleep locks
// whenever the handset is in use, and releases them only when allow_light_sleep() says
// the display, audio, session and USB link are all idle.
class PowerManager {
public:
    bool begin(uint32_t max_cpu_mhz);
    void update(const LightSleepInputs& inputs);
    // Re-acquire full clock / no-sleep immediately (e.g. on a button press, before the
    // display SPI or I2S audio start up).
    void wake();

    bool sleep_allowed() const { return released_; }
    // USB-C VBUS present, read from the M5PM1 PMIC (I2C) at most once per second.
    bool external_power_present(uint32_t now_ms);
    int16_t last_vbus_mv() const { return vbus_mv_; }

private:
    void acquire();
    void release();

    esp_pm_lock_handle_t cpu_max_lock_ = nullptr;
    esp_pm_lock_handle_t no_sleep_lock_ = nullptr;
    bool ready_ = false;
    bool released_ = false;
    bool vbus_sampled_ = false;
    uint32_t vbus_sampled_at_ms_ = 0;
    int16_t vbus_mv_ = -1;
};

} // namespace ptt
