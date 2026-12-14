#include "power_manager.h"

#include <Arduino.h>
#include <M5Unified.h>

namespace ptt {

namespace {

// XTAL clock: lowest DFS step that keeps Wi-Fi modem sleep working on ESP32-S3.
constexpr int kMinCpuMhz = 40;
constexpr int16_t kVbusPresentMv = 4000;
constexpr uint32_t kVbusSampleIntervalMs = 1000;

} // namespace

bool PowerManager::begin(uint32_t max_cpu_mhz) {
#if CONFIG_PM_ENABLE
    if (esp_pm_lock_create(ESP_PM_CPU_FREQ_MAX, 0, "ptt_cpu_max", &cpu_max_lock_) != ESP_OK ||
        esp_pm_lock_create(ESP_PM_NO_LIGHT_SLEEP, 0, "ptt_no_sleep", &no_sleep_lock_) != ESP_OK) {
        Serial.println("[power] Failed to create PM locks; light sleep disabled");
        return false;
    }
    // Hold both locks before enabling light sleep so boot never dozes mid-init.
    esp_pm_lock_acquire(cpu_max_lock_);
    esp_pm_lock_acquire(no_sleep_lock_);
    released_ = false;

    esp_pm_config_t cfg{};
    cfg.max_freq_mhz = static_cast<int>(max_cpu_mhz);
    cfg.min_freq_mhz = kMinCpuMhz;
    cfg.light_sleep_enable = true;
    const esp_err_t err = esp_pm_configure(&cfg);
    if (err != ESP_OK) {
        Serial.printf("[power] esp_pm_configure failed (%d); light sleep disabled\n",
                      static_cast<int>(err));
        return false;
    }
    ready_ = true;
    Serial.printf("[power] DFS %d-%u MHz with auto light sleep when idle\n",
                  kMinCpuMhz, static_cast<unsigned>(max_cpu_mhz));
    return true;
#else
    (void)max_cpu_mhz;
    Serial.println("[power] CONFIG_PM_ENABLE is off; light sleep unavailable");
    return false;
#endif
}

bool PowerManager::external_power_present(uint32_t now_ms) {
    if (!vbus_sampled_ || static_cast<uint32_t>(now_ms - vbus_sampled_at_ms_) >= kVbusSampleIntervalMs) {
        vbus_sampled_ = true;
        vbus_sampled_at_ms_ = now_ms;
        vbus_mv_ = M5.Power.getVBUSVoltage();
    }
    // A failed read (-1) counts as external power: stay awake rather than risk losing USB.
    return vbus_mv_ < 0 || vbus_mv_ >= kVbusPresentMv;
}

void PowerManager::update(const LightSleepInputs& inputs) {
    if (!ready_) {
        return;
    }
    const bool allow = allow_light_sleep(inputs);
    if (allow && !released_) {
        release();
    } else if (!allow && released_) {
        acquire();
    }
}

void PowerManager::wake() {
    if (ready_ && released_) {
        acquire();
    }
}

void PowerManager::acquire() {
    esp_pm_lock_acquire(cpu_max_lock_);
    esp_pm_lock_acquire(no_sleep_lock_);
    released_ = false;
}

void PowerManager::release() {
    esp_pm_lock_release(no_sleep_lock_);
    esp_pm_lock_release(cpu_max_lock_);
    released_ = true;
}

} // namespace ptt
