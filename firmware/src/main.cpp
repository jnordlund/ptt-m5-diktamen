#include <M5Unified.h>
#include <Preferences.h>
#include <driver/gpio.h>
#include <driver/rtc_io.h>
#include <esp_random.h>
#include <esp_rtc_time.h>
#include <esp_sleep.h>
#include <esp_system.h>
#include <freertos/FreeRTOS.h>
#include <freertos/semphr.h>
#include <freertos/task.h>

#include <memory>
#include <optional>

#include "audio.h"
#include "config.h"
#include "loop_profiler.h"
#include "mutex_guard.h"
#include "net.h"
#include "power_manager.h"
#include "session_controller.h"
#include "ui.h"
#include "ui_logic.h"

namespace {

ptt::SessionConfig make_session_config() {
    ptt::SessionConfig cfg{};
    esp_fill_random(&cfg.boot_id, sizeof(cfg.boot_id));
    cfg.sample_rate_hz = ptt::config::kSampleRateHz;
    cfg.ws_frame_bytes = ptt::config::kWsFrameBytes;
    cfg.max_session_ms = ptt::config::kMaxSessionDurationMs;
    cfg.max_session_bytes = ptt::config::kMaxSessionBytes;
    cfg.post_stop_timeout_ms = ptt::config::kPostStopTimeoutMs;
    cfg.result_display_ms = ptt::config::kResultDisplayMs;
    cfg.notice_display_ms = ptt::config::kNoticeDisplayMs;
    return cfg;
}

ptt::PowerManager g_power;
ptt::BatteryLevelFilter g_battery_filter;
ptt::BatteryStatus g_battery_status{};
uint32_t g_battery_sampled_at_ms = 0;
bool g_battery_sampled = false;

// Samples the PMIC at most every kBatterySampleIntervalMs (raw readings are noisy,
// especially on USB-C) and returns the filtered, cached status between samples.
ptt::BatteryStatus read_battery_status() {
    const uint32_t now_ms = millis();
    if (g_battery_sampled && (now_ms - g_battery_sampled_at_ms) < ptt::config::kBatterySampleIntervalMs) {
        return g_battery_status;
    }
    g_battery_sampled = true;
    g_battery_sampled_at_ms = now_ms;

    std::optional<uint8_t> raw_pct;
    const int32_t level = M5.Power.getBatteryLevel();
    if (level >= 0 && level <= 100) {
        raw_pct = static_cast<uint8_t>(level);
    }
    // VBUS, not CHG_STAT: the charger flickers between charging and idle on USB-C.
    g_battery_status.usb_power = g_power.external_power_present(now_ms);
    g_battery_status.pct = g_battery_filter.update(raw_pct, g_battery_status.usb_power, now_ms);
    return g_battery_status;
}

ptt::ConnectionState resolve_connection_state(bool bridge_ready, bool link_offline) {
    if (bridge_ready) {
        return ptt::ConnectionState::Ready;
    }
    return link_offline ? ptt::ConnectionState::Offline : ptt::ConnectionState::Connecting;
}

SemaphoreHandle_t g_state_mutex = nullptr;
Preferences g_prefs;
bool g_prefs_ready = false;
std::unique_ptr<ptt::SessionController> g_controller;
std::unique_ptr<ptt::HandsetAudio> g_audio;
std::unique_ptr<ptt::BridgeLink> g_bridge_link;
ptt::HandsetUi g_ui;
ptt::BacklightController g_backlight(ptt::config::kBacklightDimAfterMs,
                                     ptt::config::kBacklightOffAfterMs);
bool g_btn_b_woke_screen = false;
bool g_buffered_ready = false;
bool g_boot_ok = false;
ptt::IdleSleepPolicy g_idle_sleep(ptt::config::kDeepSleepAfterIdleMs);

// StickS3 wiring: BtnA = GPIO11, BtnB = GPIO12 (both RTC-capable, active low);
// display backlight = GPIO38 (active high, not an RTC pad).
constexpr gpio_num_t kBtnAGpio = GPIO_NUM_11;
constexpr gpio_num_t kBtnBGpio = GPIO_NUM_12;
constexpr gpio_num_t kBacklightGpio = GPIO_NUM_38;

// A BtnB press that woke the handset from deep sleep must not also count as a click
// (single click = Enter on the Mac). Ignore BtnB until it has been released this long.
constexpr uint32_t kWakeButtonSettleMs = 600;
bool g_ignore_btn_b_after_wake = false;
uint32_t g_btn_b_released_at_ms = 0;

// Survives deep sleep: lets the next boot report how long the handset actually slept.
RTC_DATA_ATTR uint64_t g_rtc_sleep_started_us = 0;
RTC_DATA_ATTR uint32_t g_rtc_deep_sleep_count = 0;

// M5PM1 PMIC (internal I2C 0x6E). At every boot M5GFX switches its GPIO2 high, which powers
// the L3B rail (LCD panel + backlight, ES8311 codec/mic, speaker amp), and sets I2C_CFG to 0,
// which keeps the PM1's own MCU from ever idling. Both would otherwise stay that way through
// deep sleep; the next boot turns them back on.
constexpr uint8_t kPm1Address = 0x6E;
constexpr uint32_t kPm1I2cFreq = 100000;
constexpr uint8_t kPm1RegI2cCfg = 0x09;   // [3:0] I2C idle sleep timeout in s (0 = never)
constexpr uint8_t kPm1RegGpioOut = 0x11;  // output latch, one bit per PM1 GPIO
constexpr uint8_t kPm1I2cSleepAfter1s = 0x01;
constexpr uint8_t kPm1Gpio2L3bRail = 1U << 2;

void power_down_board_for_deep_sleep() {
    // I2C_CFG first: once L3B is off the unpowered codec may load the shared I2C bus.
    const bool pm1_idle =
        M5.In_I2C.writeRegister8(kPm1Address, kPm1RegI2cCfg, kPm1I2cSleepAfter1s, kPm1I2cFreq);
    const bool l3b_off = M5.In_I2C.bitOff(kPm1Address, kPm1RegGpioOut, kPm1Gpio2L3bRail, kPm1I2cFreq);
    Serial.printf("[power] PM1 idle sleep %s, L3B rail %s\n", pm1_idle ? "on" : "FAILED",
                  l3b_off ? "off" : "FAILED");
}

void enter_deep_sleep() {
    Serial.printf("[power] No button activity for %u s; entering deep sleep (wake: BtnA/BtnB)\n",
                  static_cast<unsigned>(ptt::config::kDeepSleepAfterIdleMs / 1000U));
    if (!g_bridge_link->prepare_for_deep_sleep(ptt::config::kDeepSleepShutdownTimeoutMs)) {
        Serial.println("[power] Net task did not park in time; sleeping anyway");
    }
    // Mic/speaker are already idle (codec powered down). Blank and sleep the panel, then
    // hold the backlight pin low: digital pads float in deep sleep and could light it.
    g_ui.set_backlight(ptt::BacklightLevel::Off);
    M5.Display.sleep();
    gpio_set_direction(kBacklightGpio, GPIO_MODE_OUTPUT);
    gpio_set_level(kBacklightGpio, 0);
    gpio_hold_en(kBacklightGpio);
    gpio_deep_sleep_hold_en();
    power_down_board_for_deep_sleep();

    // Auto light sleep leaves a timer wakeup armed for the next FreeRTOS tick; without
    // clearing it, deep sleep ends after <1 s. Only the buttons may wake the handset.
    esp_sleep_disable_wakeup_source(ESP_SLEEP_WAKEUP_ALL);
    const uint64_t wake_mask = (1ULL << kBtnAGpio) | (1ULL << kBtnBGpio);
    for (const gpio_num_t pin : {kBtnAGpio, kBtnBGpio}) {
        rtc_gpio_pullup_en(pin);
        rtc_gpio_pulldown_dis(pin);
    }
    esp_sleep_pd_config(ESP_PD_DOMAIN_RTC_PERIPH, ESP_PD_OPTION_ON); // keep pull-ups alive
    esp_sleep_enable_ext1_wakeup_io(wake_mask, ESP_EXT1_WAKEUP_ANY_LOW);
    ++g_rtc_deep_sleep_count;
    g_rtc_sleep_started_us = esp_rtc_get_time_us();
    Serial.flush();
    esp_deep_sleep_start();
}

// Deep sleep follows the same idle rules as light sleep (screen off, no audio, quiescent
// session, battery only) plus 20 min without button presses and both buttons released.
void maybe_enter_deep_sleep(uint32_t now_ms, ptt::LightSleepInputs inputs) {
#if PTT_DEEP_SLEEP_IGNORE_VBUS
    inputs.external_power = false; // test builds: exercise deep sleep while on USB
#endif
    if (!g_idle_sleep.should_sleep(ptt::allow_light_sleep(inputs), now_ms)) {
        return;
    }
    if (M5.BtnA.isPressed() || M5.BtnB.isPressed()) {
        return;
    }
    enter_deep_sleep();
}

void render_fatal_error(const char* message) {
    ptt::UiFrame fatal{};
    fatal.session.phase = ptt::UiPhase::Error;
    fatal.session.text = message;
    fatal.connection = ptt::ConnectionState::Offline;
    fatal.battery = read_battery_status();
    fatal.now_ms = millis();
    g_ui.render(fatal);
}

} // namespace

#if PTT_POWER_DIAG
uint32_t g_last_diag_ms = 0;
ptt::diag::LoopProfiler g_loop_profiler;

// Prints per-task CPU share (IDLE0/IDLE1 high = low load), CPU clock and die temperature.
// Light sleep drops USB while asleep, so also dump once shortly after a button wakes the
// handset and the Serial/JTAG link has re-enumerated.
uint32_t g_diag_after_wake_ms = 0;
bool g_diag_after_wake_pending = false;

void log_power_diagnostics(uint32_t now_ms) {
    const bool wake_dump_due =
        g_diag_after_wake_pending && static_cast<int32_t>(now_ms - g_diag_after_wake_ms) >= 0;
    if (!wake_dump_due &&
        static_cast<uint32_t>(now_ms - g_last_diag_ms) < ptt::config::kPowerDiagIntervalMs) {
        return;
    }
    g_diag_after_wake_pending = false;
    g_loop_profiler.report_and_reset(now_ms - g_last_diag_ms);
    g_last_diag_ms = now_ms;
    static char stats[1536];
    vTaskGetRunTimeStats(stats);
    Serial.printf("--- [diag] CPU %u MHz, chip %.1f C, free heap %u, sleep allowed %d, VBUS %d mV ---\n%s",
                  static_cast<unsigned>(getCpuFrequencyMhz()),
                  static_cast<double>(temperatureRead()),
                  static_cast<unsigned>(ESP.getFreeHeap()),
                  g_power.sleep_allowed() ? 1 : 0,
                  static_cast<int>(g_power.last_vbus_mv()),
                  stats);
#if CONFIG_PM_PROFILING
    // Cumulative time per power mode since boot (LIGHT_SLEEP row = auto light sleep).
    char* pm_buf = nullptr;
    size_t pm_len = 0;
    if (FILE* pm_out = open_memstream(&pm_buf, &pm_len); pm_out != nullptr) {
        esp_pm_dump_locks(pm_out);
        fclose(pm_out);
        Serial.print(pm_buf);
        free(pm_buf);
    }
#endif
}
#endif

void setup() {
    // Drop from the 240 MHz default before peripherals start; APB stays at 80 MHz on ESP32-S3.
    setCpuFrequencyMhz(ptt::config::kCpuFrequencyMhz);

    // Release the backlight pin held low through deep sleep before the display starts.
    const esp_sleep_wakeup_cause_t wake_cause = esp_sleep_get_wakeup_cause();
    const uint64_t wake_pins =
        (wake_cause == ESP_SLEEP_WAKEUP_EXT1) ? esp_sleep_get_ext1_wakeup_status() : 0;
    gpio_hold_dis(kBacklightGpio);
    gpio_deep_sleep_hold_dis();

    auto cfg = M5.config();
    // BtnPWR is unused; without this M5.update() polls the PMIC over I2C every ~4 ms
    // (~1.1 ms at 240 MHz, ~1.85 ms at 80 MHz per call), dominating idle CPU load.
    cfg.pmic_button = false;
    // The PM1 5 V boost only feeds the Grove/HAT port, which the Handset does not use;
    // it otherwise idles on the battery around the clock.
    cfg.output_power = false;
    // The IMU is unused; skipping its init leaves the BMI270 in its low-power reset state.
    cfg.internal_imu = false;
    M5.begin(cfg);
    Serial.begin(115200);
    Serial.printf("[handset] Booting StickS3 Handset (CPU %u MHz)\n",
                  static_cast<unsigned>(getCpuFrequencyMhz()));
    if (esp_reset_reason() == ESP_RST_DEEPSLEEP) {
        const uint64_t slept_ms = (esp_rtc_get_time_us() - g_rtc_sleep_started_us) / 1000ULL;
        Serial.printf("[power] Deep sleep #%u ended after %llu ms (wake cause %d, ext1 pins 0x%llx)\n",
                      static_cast<unsigned>(g_rtc_deep_sleep_count),
                      static_cast<unsigned long long>(slept_ms), static_cast<int>(wake_cause),
                      static_cast<unsigned long long>(wake_pins));
    } else {
        Serial.printf("[power] Reset reason %d\n", static_cast<int>(esp_reset_reason()));
    }
    if (wake_cause == ESP_SLEEP_WAKEUP_EXT1) {
        const bool by_a = (wake_pins & (1ULL << kBtnAGpio)) != 0;
        const bool by_b = (wake_pins & (1ULL << kBtnBGpio)) != 0;
        Serial.printf("[power] Woke from deep sleep via %s (BtnA held at boot: %s)\n",
                      by_a ? "BtnA" : (by_b ? "BtnB" : "unknown pin"),
                      gpio_get_level(kBtnAGpio) == 0 ? "yes" : "no");
        g_ignore_btn_b_after_wake = by_b;
    }

    g_ui.begin();
    g_backlight.reset_at_boot(millis());

    g_state_mutex = xSemaphoreCreateMutex();
    g_controller = std::make_unique<ptt::SessionController>(make_session_config());
    g_audio = std::make_unique<ptt::HandsetAudio>();

    g_prefs_ready = g_prefs.begin(ptt::config::kNvsNamespace, false);
    if (g_prefs_ready) {
        const bool saved_muted = g_prefs.getBool(ptt::config::kNvsMuteKey, false);
        g_controller->set_muted(saved_muted);
        Serial.printf("[handset] Loaded Chirp mute from NVS: %s\n",
                      saved_muted ? "MUTED" : "UNMUTED");
    } else {
        Serial.println("[handset] Warning: failed to open NVS Preferences");
    }

    if (g_state_mutex == nullptr || !g_audio->begin()) {
        render_fatal_error("Audio/PSRAM error");
        return;
    }

    g_bridge_link = std::make_unique<ptt::BridgeLink>(
        *g_controller, *g_audio->ring_buffer(), g_state_mutex);
    if (!g_bridge_link->start()) {
        render_fatal_error("Network error");
        return;
    }

    g_power.begin(ptt::config::kCpuFrequencyMhz);
    g_boot_ok = true;
}

void loop() {
    if (!g_boot_ok) {
        vTaskDelay(pdMS_TO_TICKS(500));
        return;
    }

    PTT_PROF(begin_iteration());
    M5.update();
    const uint32_t now_ms = millis();
    PTT_PROF(mark(ptt::diag::LoopSection::Update));

    // Swallow the BtnB press that woke the handset until BtnB has settled released, so
    // the wake never turns into an Enter click or a mute toggle.
    if (g_ignore_btn_b_after_wake) {
        if (M5.BtnB.isPressed()) {
            g_btn_b_released_at_ms = 0;
        } else if (g_btn_b_released_at_ms == 0) {
            g_btn_b_released_at_ms = now_ms == 0 ? 1 : now_ms;
        } else if (static_cast<uint32_t>(now_ms - g_btn_b_released_at_ms) >= kWakeButtonSettleMs) {
            g_ignore_btn_b_after_wake = false;
        }
    }
    const bool btn_b_live = !g_ignore_btn_b_after_wake;

    if (M5.BtnA.wasPressed() || M5.BtnB.wasPressed()) {
        g_idle_sleep.on_activity(now_ms);
#if PTT_POWER_DIAG
        if (g_power.sleep_allowed()) {
            g_diag_after_wake_pending = true;
            g_diag_after_wake_ms = now_ms + 3000;
        }
#endif
        g_power.wake();
        g_bridge_link->nudge();
    }

    // 1. Account for DMA bytes captured since last loop iteration.
    const size_t captured_delta = g_audio->consume_captured_bytes();
    if (captured_delta > 0) {
        if (ptt::MutexGuard lock(g_state_mutex); lock) {
            g_controller->on_audio_captured(captured_delta, now_ms);
        }
    }

    // 2. BtnB pressed:
    //    - During an active Dictation Session -> cancel immediately.
    //    - Outside capture -> wake backlight (keeping Enter suppressed if the screen was off).
    if (btn_b_live && M5.BtnB.wasPressed()) {
        const bool audio_capturing = g_audio->is_capturing();
        if (audio_capturing) {
            // Stop DMA & end Mic first so no trailing DMA chunks land after discard().
            g_audio->stop_capture();
            (void)g_audio->consume_captured_bytes();
        }
        bool controller_was_capturing = audio_capturing;
        if (ptt::MutexGuard lock(g_state_mutex); lock) {
            controller_was_capturing = controller_was_capturing || g_controller->is_capturing();
            // A wake press must never discard the saved session.
            if (!g_controller->is_buffered() || g_backlight.is_awake()) {
                g_controller->on_button_b_down(now_ms, *g_audio->ring_buffer());
            }
        }
        if (controller_was_capturing) {
            g_backlight.on_activity(now_ms);
            g_btn_b_woke_screen = false;
        } else {
            const bool was_awake = g_backlight.on_user_wake(now_ms);
            g_btn_b_woke_screen = !was_awake;
            if (!was_awake) {
                Serial.println("[handset] BtnB woke screen");
            }
        }
    }

    // 3. BtnB single-click while awake -> send Enter to Bridge (asleep click only woke screen);
    //    BtnB double-click while idle -> toggle Chirp mute and persist to NVS.
    if (btn_b_live && M5.BtnB.wasSingleClicked()) {
        const bool screen_awake_before_click = !g_btn_b_woke_screen;
        g_btn_b_woke_screen = false;
        bool queued_enter = false;
        if (ptt::MutexGuard lock(g_state_mutex); lock) {
            queued_enter = g_controller->on_button_b_single_click(screen_awake_before_click);
        }
        if (queued_enter) {
            Serial.println("[handset] BtnB single-click -> queued Enter");
        }
    }

    if (btn_b_live && M5.BtnB.wasDoubleClicked()) {
        g_btn_b_woke_screen = false;
        g_backlight.on_activity(now_ms);
        bool toggled = false;
        bool new_muted = false;
        if (ptt::MutexGuard lock(g_state_mutex); lock) {
            toggled = g_controller->on_button_b_double_click();
            new_muted = g_controller->is_muted();
        }
        if (toggled) {
            if (g_prefs_ready) {
                g_prefs.putBool(ptt::config::kNvsMuteKey, new_muted);
            }
            Serial.printf("[handset] Chirp mute toggled -> %s (NVS %s)\n",
                          new_muted ? "MUTED" : "UNMUTED",
                          g_prefs_ready ? "saved" : "unavailable");
        }
    }

    // 4. BtnA sends a buffered session or starts a new one. Wake before confirming.
    if (M5.BtnA.wasPressed()) {
        const bool was_awake = g_backlight.is_awake();
        g_backlight.on_activity(now_ms);
        g_ui.set_backlight(ptt::BacklightLevel::Full);
        bool should_capture = false;
        bool muted_for_start = false;
        if (ptt::MutexGuard lock(g_state_mutex); lock) {
            if (!g_controller->is_buffered() || was_awake) {
                g_controller->on_button_a_down(now_ms, read_battery_status().pct,
                                               *g_audio->ring_buffer());
            }
            should_capture = g_controller->is_capturing();
            if (should_capture) {
                const bool has_start_chirp =
                    (g_controller->take_pending_chirp() == ptt::ChirpKind::Start);
                muted_for_start = g_controller->is_muted() || !has_start_chirp;
            }
        }
        if (should_capture) {
            if (!g_audio->start_capture(muted_for_start)) {
                Serial.println("[handset] Audio capture start failed");
                if (ptt::MutexGuard lock(g_state_mutex); lock) {
                    g_controller->on_capture_start_failed(millis(), *g_audio->ring_buffer());
                }
            }
        }
    }

    // 5. BtnA released -> stop DMA & end Mic first so the final 20 ms lands before stop.
    if (M5.BtnA.wasReleased()) {
        if (g_audio->is_capturing()) {
            g_audio->stop_capture();
        }
        const size_t tail_delta = g_audio->consume_captured_bytes();
        if (ptt::MutexGuard lock(g_state_mutex); lock) {
            if (tail_delta > 0) {
                g_controller->on_audio_captured(tail_delta, now_ms);
            }
            g_controller->on_button_a_up(now_ms);
        }
    }

    PTT_PROF(mark(ptt::diag::LoopSection::Buttons));

    // 6. Advance timers (120 s cap, 10 s auto-send window, banner expiry) & check capture state.
    bool controller_capturing = false;
    if (ptt::MutexGuard lock(g_state_mutex); lock) {
        g_controller->tick(now_ms, *g_audio->ring_buffer());
        controller_capturing = g_controller->is_capturing();
    }

    // Stop DMA if SessionController ended capture automatically (120 s cap),
    // then notify controller so the final DMA tail flushes before stop is emitted.
    if (g_audio->is_capturing() && !controller_capturing) {
        g_audio->stop_capture();
        const size_t tail_delta = g_audio->consume_captured_bytes();
        if (ptt::MutexGuard lock(g_state_mutex); lock) {
            if (tail_delta > 0) {
                g_controller->on_audio_captured(tail_delta, millis());
            }
            g_controller->on_capture_stopped(millis());
        }
    }

    PTT_PROF(mark(ptt::diag::LoopSection::Tick));

    // 7. Update backlight (full 5 s, dimmed until 30 s, then off), render UI, then play Chirp.
    ptt::UiFrame frame{};
    ptt::ChirpKind pending_chirp = ptt::ChirpKind::None;
    bool muted = false;
    if (ptt::MutexGuard lock(g_state_mutex); lock) {
        frame.now_ms = millis();
        frame.session = g_controller->ui_snapshot(frame.now_ms);
        muted = g_controller->is_muted();
        if (!g_audio->is_capturing()) {
            pending_chirp = g_controller->take_pending_chirp();
        }
    }

    // Let the display sleep while a recording is held, then light the prompt on reconnect.
    const bool buffered = frame.session.phase == ptt::UiPhase::Buffered;
    const bool ready_to_send = buffered && frame.session.bridge_ready;
    if (ready_to_send && !g_buffered_ready) {
        g_backlight.on_activity(frame.now_ms);
    }
    g_buffered_ready = ready_to_send;
    const bool is_idle = (buffered || frame.session.phase == ptt::UiPhase::Ready ||
                          frame.session.phase == ptt::UiPhase::Connecting);
    g_backlight.tick(frame.now_ms, is_idle);
    g_ui.set_backlight(g_backlight.level());

    if (g_backlight.is_awake()) {
        frame.connection =
            resolve_connection_state(frame.session.bridge_ready, g_bridge_link->is_offline());
        frame.battery = read_battery_status();
        frame.raw_vu_level = g_audio->latest_vu_level();
        g_ui.render(frame);
    }

    PTT_PROF(mark(ptt::diag::LoopSection::Ui));

    if (pending_chirp != ptt::ChirpKind::None) {
        g_audio->play_chirp(pending_chirp, muted);
    }
    PTT_PROF(mark(ptt::diag::LoopSection::Chirp));

    // Screen asleep and no audio in flight: poll buttons at 20 Hz instead of 200 Hz.
    const bool deep_idle = !g_backlight.is_awake() && !g_audio->is_capturing();
    PTT_PROF(end_iteration(deep_idle));

    // Allow DFS + auto light sleep only while fully idle and not attached to a computer.
    ptt::LightSleepInputs sleep_inputs{};
    sleep_inputs.screen_awake = g_backlight.is_awake();
    sleep_inputs.audio_active =
        g_audio->is_capturing() || M5.Mic.isRunning() || M5.Speaker.isRunning();
    if (ptt::MutexGuard lock(g_state_mutex); lock) {
        sleep_inputs.session_quiescent = g_controller->is_quiescent();
    }
    sleep_inputs.external_power = g_power.external_power_present(millis());
#if PTT_POWER_DIAG
    const bool was_sleep_allowed = g_power.sleep_allowed();
#endif
    g_power.update(sleep_inputs);
    maybe_enter_deep_sleep(millis(), sleep_inputs);
#if PTT_POWER_DIAG
    // Plugging USB back in (or any other wake) re-enables the link: dump residency soon after.
    if (was_sleep_allowed && !g_power.sleep_allowed()) {
        g_diag_after_wake_pending = true;
        g_diag_after_wake_ms = millis() + 3000;
    }
#endif

#if PTT_POWER_DIAG
    log_power_diagnostics(millis());
#endif
    vTaskDelay(pdMS_TO_TICKS(deep_idle ? ptt::config::kMainLoopIdleTickMs
                                       : ptt::config::kMainLoopActiveTickMs));
}
