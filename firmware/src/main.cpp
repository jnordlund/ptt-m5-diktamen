#include <M5Unified.h>
#include <Preferences.h>
#include <freertos/FreeRTOS.h>
#include <freertos/semphr.h>
#include <freertos/task.h>

#include <memory>
#include <optional>

#include "audio.h"
#include "config.h"
#include "mutex_guard.h"
#include "net.h"
#include "session_controller.h"
#include "ui.h"

namespace {

ptt::SessionConfig make_session_config() {
    ptt::SessionConfig cfg{};
    cfg.sample_rate_hz = ptt::config::kSampleRateHz;
    cfg.ws_frame_bytes = ptt::config::kWsFrameBytes;
    cfg.max_session_ms = ptt::config::kMaxSessionDurationMs;
    cfg.max_session_bytes = ptt::config::kMaxSessionBytes;
    cfg.post_stop_timeout_ms = ptt::config::kPostStopTimeoutMs;
    cfg.result_display_ms = ptt::config::kResultDisplayMs;
    cfg.notice_display_ms = ptt::config::kNoticeDisplayMs;
    return cfg;
}

std::optional<uint8_t> read_battery_pct() {
    const int32_t level = M5.Power.getBatteryLevel();
    if (level < 0 || level > 100) {
        return std::nullopt;
    }
    return static_cast<uint8_t>(level);
}

SemaphoreHandle_t g_state_mutex = nullptr;
Preferences g_prefs;
bool g_prefs_ready = false;
std::unique_ptr<ptt::SessionController> g_controller;
std::unique_ptr<ptt::HandsetAudio> g_audio;
std::unique_ptr<ptt::BridgeLink> g_bridge_link;
ptt::HandsetUi g_ui;
bool g_boot_ok = false;

} // namespace

void setup() {
    auto cfg = M5.config();
    M5.begin(cfg);
    Serial.begin(115200);
    Serial.println("[handset] Booting StickS3 Handset");

    g_ui.begin();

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
        ptt::UiSnapshot fatal{};
        fatal.phase = ptt::UiPhase::Error;
        fatal.text = "Audio/PSRAM fel";
        g_ui.render(fatal);
        return;
    }

    g_bridge_link = std::make_unique<ptt::BridgeLink>(
        *g_controller, *g_audio->ring_buffer(), g_state_mutex);
    if (!g_bridge_link->start()) {
        ptt::UiSnapshot fatal{};
        fatal.phase = ptt::UiPhase::Error;
        fatal.text = "Natverksfel";
        g_ui.render(fatal);
        return;
    }

    g_boot_ok = true;
}

void loop() {
    if (!g_boot_ok) {
        vTaskDelay(pdMS_TO_TICKS(500));
        return;
    }

    M5.update();
    const uint32_t now_ms = millis();

    // 1. Account for DMA bytes captured since last loop iteration.
    const size_t captured_delta = g_audio->consume_captured_bytes();
    if (captured_delta > 0) {
        if (ptt::MutexGuard lock(g_state_mutex); lock) {
            g_controller->on_audio_captured(captured_delta, now_ms);
        }
    }

    // 2. BtnB pressed during an active Dictation Session -> cancel immediately.
    if (M5.BtnB.wasPressed()) {
        if (g_audio->is_capturing()) {
            // Stop DMA & end Mic first so no trailing DMA chunks land after discard().
            g_audio->stop_capture();
            (void)g_audio->consume_captured_bytes();
        }
        if (ptt::MutexGuard lock(g_state_mutex); lock) {
            g_controller->on_button_b_down(now_ms, *g_audio->ring_buffer());
        }
    }

    // 3. BtnB single-click while awake -> send Enter to Bridge;
    //    BtnB double-click while idle -> toggle Chirp mute and persist to NVS.
    if (M5.BtnB.wasSingleClicked()) {
        bool queued_enter = false;
        if (ptt::MutexGuard lock(g_state_mutex); lock) {
            // Backlight idle sleep lands in #12; screen is always awake until then.
            constexpr bool kScreenAwake = true;
            queued_enter = g_controller->on_button_b_single_click(kScreenAwake);
        }
        if (queued_enter) {
            Serial.println("[handset] BtnB single-click -> queued Enter");
        }
    }

    if (M5.BtnB.wasDoubleClicked()) {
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

    // 4. BtnA pressed -> start Dictation Session, play Start-Chirp, and open Mic capture.
    if (M5.BtnA.wasPressed()) {
        bool should_capture = false;
        bool muted_for_start = false;
        if (ptt::MutexGuard lock(g_state_mutex); lock) {
            g_controller->on_button_a_down(now_ms, read_battery_pct(), *g_audio->ring_buffer());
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

    // 6. Advance timers (60 s cap, 10 s post-stop timeout, banner expiry) & check capture state.
    bool controller_capturing = false;
    if (ptt::MutexGuard lock(g_state_mutex); lock) {
        g_controller->tick(now_ms, *g_audio->ring_buffer());
        controller_capturing = g_controller->is_capturing();
    }

    // Stop DMA if SessionController ended capture automatically (60 s cap or disconnect),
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

    // 7. Render UI immediately, then play any pending half-duplex Chirp (Stop / Cancel / Error).
    ptt::UiSnapshot snap{};
    ptt::ChirpKind pending_chirp = ptt::ChirpKind::None;
    bool muted = false;
    if (ptt::MutexGuard lock(g_state_mutex); lock) {
        const uint32_t ui_now = millis();
        snap = g_controller->ui_snapshot(ui_now);
        muted = g_controller->is_muted();
        if (!g_audio->is_capturing()) {
            pending_chirp = g_controller->take_pending_chirp();
        }
    }

    g_ui.render(snap);

    if (pending_chirp != ptt::ChirpKind::None) {
        g_audio->play_chirp(pending_chirp, muted);
    }

    vTaskDelay(pdMS_TO_TICKS(5));
}
