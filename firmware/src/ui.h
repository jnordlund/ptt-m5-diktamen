#pragma once

#include <M5GFX.h>

#include <cstdint>
#include <optional>
#include <string>

#include "session_controller.h"
#include "ui_logic.h"

namespace ptt {

enum class ConnectionState {
    Offline,
    Connecting,
    Ready,
};

struct UiFrame {
    UiSnapshot session;
    ConnectionState connection = ConnectionState::Offline;
    std::optional<uint8_t> battery_pct;
    bool charging = false;
    float raw_vu_level = 0.0f;
    uint32_t now_ms = 0;
};

// Full Phase 2 portrait (135x240) walkie-talkie UI with sprite double-buffering,
// ~30 FPS VU-meter, Swedish UTF-8 preview (åäö), battery/charging bar, and backlight sleep.
class HandsetUi {
public:
    void begin();
    void set_backlight(bool awake);
    void render(const UiFrame& frame);

private:
    struct RenderedState {
        UiPhase phase = UiPhase::Connecting;
        ConnectionState connection = ConnectionState::Offline;
        bool buffering = false;
        bool muted = false;
        std::optional<uint8_t> battery_pct;
        bool charging = false;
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
                   battery_pct == other.battery_pct &&
                   charging == other.charging &&
                   elapsed_sec == other.elapsed_sec &&
                   vu_step == other.vu_step &&
                   anim_step == other.anim_step &&
                   text == other.text &&
                   latency_ms == other.latency_ms;
        }
    };

    void draw_top_bar(const UiFrame& frame);
    void draw_mute_icon(int x, int y, uint16_t color);
    void draw_battery(int x, int y, std::optional<uint8_t> pct, bool charging);
    void draw_idle_body(const UiFrame& frame);
    void draw_on_air_body(const UiFrame& frame, float smooth_vu);
    void draw_transcribing_body(const UiFrame& frame, uint8_t anim_step);
    void draw_result_body(const UiFrame& frame);
    void draw_notice_body(const UiFrame& frame, uint16_t bg, uint16_t accent, const char* title);

    M5Canvas canvas_;
    bool canvas_ready_ = false;
    bool backlight_awake_ = true;
    VuMeter vu_meter_;
    uint32_t last_dynamic_frame_ms_ = 0;
    std::optional<RenderedState> last_rendered_;
};

} // namespace ptt
