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

struct LightSleepInputs {
    bool screen_awake = true;
    bool audio_active = true;      // Mic capture or Chirp playback
    bool session_quiescent = false; // SessionController::is_quiescent()
    bool external_power = true;    // USB-C VBUS present (computer or charger)
};

// Automatic light sleep (and CPU/APB down-clocking) is only used on battery while the
// handset is fully idle. The display SPI, I2S audio and PMIC I2C need a fixed APB clock,
// and light sleep powers down the USB Serial/JTAG PHY: a sleeping handset plugged into a
// computer could not enumerate, so flashing and logs would need a manual reset. Any VBUS
// (computer or charger) therefore keeps the chip awake; on USB power the savings do not matter.
bool allow_light_sleep(const LightSleepInputs& in);

// Puts the handset into deep sleep after a long stretch without button presses, as long
// as it is otherwise idle (see allow_light_sleep()). A BtnA/BtnB press wakes it with a
// fresh boot; holding BtnA through the boot starts a Dictation Session right away.
class IdleSleepPolicy {
public:
    explicit IdleSleepPolicy(uint32_t sleep_after_idle_ms);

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
