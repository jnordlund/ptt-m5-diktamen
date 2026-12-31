#pragma once

#include <M5GFX.h>

#include <cstdint>
#include <optional>
#include <string>

#include "audio_metrics.h"
#include "session_controller.h"
#include "ui_logic.h"

namespace ptt {

enum class ConnectionState {
    Offline,
    Connecting,
    Ready,
};

struct BatteryStatus {
    std::optional<uint8_t> pct;
    bool usb_power = false; // USB-C connected (shown as the charging bolt)

    bool operator==(const BatteryStatus& other) const {
        return pct == other.pct && usb_power == other.usb_power;
    }
};

struct UiFrame {
    UiSnapshot session;
    ConnectionState connection = ConnectionState::Connecting;
    BatteryStatus battery;
    float raw_vu_level = 0.0f;
    uint32_t now_ms = 0;
};

// Full Phase 2 portrait (135x240) walkie-talkie UI with sprite double-buffering,
// ~30 FPS VU-meter, Swedish UTF-8 preview (åäö), battery/charging bar, and backlight sleep.
class HandsetUi {
public:
    void begin();
    void set_backlight(BacklightLevel level);
    void render(const UiFrame& frame);

private:
    struct RenderedState {
        UiPhase phase = UiPhase::Connecting;
        ConnectionState connection = ConnectionState::Connecting;
        bool buffering = false;
        bool muted = false;
        BatteryStatus battery;
        uint32_t elapsed_sec = 0;
        uint8_t vu_step = 0;
        uint8_t anim_step = 0;
        std::string text;
        uint64_t latency_ms = 0;

        bool operator==(const RenderedState& other) const {
            return phase == other.phase &&
                   connection == other.connection &&
                   buffering == other.buffering &&
                   muted == other.muted &&
                   battery == other.battery &&
                   elapsed_sec == other.elapsed_sec &&
                   vu_step == other.vu_step &&
                   anim_step == other.anim_step &&
                   text == other.text &&
                   latency_ms == other.latency_ms;
        }
    };

    void draw_top_bar(const UiFrame& frame);
    void draw_mute_icon(int x, int y, uint16_t color);
    void draw_battery(int right_x, int y, const BatteryStatus& battery);
    void draw_wrapped_lines(const std::string& text,
                            size_t max_chars,
                            size_t max_lines,
                            int x,
                            int start_y,
                            textdatum_t datum);
    void draw_idle_body(const UiFrame& frame);
    void draw_on_air_body(const UiFrame& frame, float smooth_vu);
    void draw_transcribing_body(const UiFrame& frame, uint8_t anim_step);
    void draw_buffered_body(const UiFrame& frame);
    void draw_result_body(const UiFrame& frame);
    void draw_notice_body(const UiFrame& frame, uint16_t bg, uint16_t accent, const char* title);

    M5Canvas canvas_;
    bool canvas_ready_ = false;
    BacklightLevel backlight_level_ = BacklightLevel::Full;
    VuMeter vu_meter_;
    uint32_t last_dynamic_frame_ms_ = 0;
    std::optional<RenderedState> last_rendered_;
};

} // namespace ptt
