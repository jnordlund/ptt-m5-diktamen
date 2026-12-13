#include <M5Unified.h>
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
    Serial.println("[handset] Booting StickS3 Handset MVP");

    g_ui.begin();

    g_state_mutex = xSemaphoreCreateMutex();
    g_controller = std::make_unique<ptt::SessionController>(make_session_config());
    g_audio = std::make_unique<ptt::HandsetAudio>();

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

    // 2. BtnA pressed -> start Dictation Session and DMA capture immediately.
    if (M5.BtnA.wasPressed()) {
        bool should_capture = false;
        if (ptt::MutexGuard lock(g_state_mutex); lock) {
            g_controller->on_button_a_down(now_ms, read_battery_pct(), *g_audio->ring_buffer());
            should_capture = g_controller->is_capturing();
        }
        if (should_capture) {
            g_audio->start_capture();
        }
    }

    // 3. BtnA released -> stop DMA capture first so the final 20 ms lands before stop.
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

    // 4. Advance timers (60 s cap, 10 s post-stop timeout, banner expiry) & check capture state.
    bool controller_capturing = false;
    ptt::UiSnapshot snap{};
    if (ptt::MutexGuard lock(g_state_mutex); lock) {
        g_controller->tick(now_ms, *g_audio->ring_buffer());
        controller_capturing = g_controller->is_capturing();
        snap = g_controller->ui_snapshot(now_ms);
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
            snap = g_controller->ui_snapshot(millis());
        }
    }

    g_ui.render(snap);
    vTaskDelay(pdMS_TO_TICKS(5));
}
