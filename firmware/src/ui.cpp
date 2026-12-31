#include "ui.h"

#include <M5Unified.h>
#include <algorithm>
#include <cmath>
#include <cstdio>

#include "config.h"

namespace ptt {

namespace {

constexpr int kScreenWidth = 135;
constexpr int kScreenHeight = 240;
constexpr int kTopBarHeight = 24;
constexpr int kBodyTop = kTopBarHeight + 1;
constexpr int kBodyHeight = kScreenHeight - kBodyTop;

constexpr int kVuSegmentCount = 12;
constexpr size_t kPreviewCharsPerLine = 16;
constexpr size_t kPreviewMaxLines = 6;
constexpr size_t kNoticeCharsPerLine = 15;
constexpr size_t kNoticeMaxLines = 5;

uint16_t rgb565(uint8_t r, uint8_t g, uint8_t b) {
    return static_cast<uint16_t>(((r & 0xF8U) << 8) | ((g & 0xFCU) << 3) | (b >> 3));
}

const uint16_t kColorTopBarBg = rgb565(18, 22, 30);
const uint16_t kColorDivider = rgb565(46, 54, 68);
const uint16_t kColorIdleBg = rgb565(10, 13, 18);
const uint16_t kColorOnAirBg = rgb565(52, 6, 8);
const uint16_t kColorTranscribingBg = rgb565(8, 22, 46);
const uint16_t kColorResultBg = rgb565(6, 36, 18);
const uint16_t kColorEmptyBg = rgb565(44, 34, 6);
const uint16_t kColorCancelledBg = rgb565(34, 22, 44);
const uint16_t kColorErrorBg = rgb565(56, 14, 6);
const uint16_t kColorMutedText = rgb565(152, 162, 178);
const uint16_t kColorDimText = rgb565(112, 122, 138);
const uint16_t kColorVuOff = rgb565(42, 18, 20);
const uint16_t kColorGreen = rgb565(46, 213, 115);
const uint16_t kColorYellow = rgb565(255, 200, 48);
const uint16_t kColorRed = rgb565(255, 71, 87);
const uint16_t kColorCyan = rgb565(72, 198, 255);
const uint16_t kColorOrange = rgb565(255, 140, 50);

struct ConnectionStyle {
    uint16_t accent;
    const char* title;
    const char* subtitle;
};

ConnectionStyle style_for_connection(ConnectionState state) {
    switch (state) {
        case ConnectionState::Ready:
            return {kColorGreen, "READY", "Hold BtnA and talk"};
        case ConnectionState::Connecting:
            return {kColorYellow, "CONNECTING...", "Finding Bridge..."};
        case ConnectionState::Offline:
            return {kColorRed, "OFFLINE", "No connection"};
    }
    return {kColorRed, "OFFLINE", "No connection"};
}

} // namespace

void HandsetUi::begin() {
    M5.Display.setRotation(0); // Portrait 135x240
    M5.Display.setBrightness(config::kDisplayBrightnessAwake);
    M5.Display.fillScreen(kColorIdleBg);

    canvas_.setColorDepth(16);
    canvas_.setPsram(true);
    canvas_ready_ = (canvas_.createSprite(kScreenWidth, kScreenHeight) != nullptr);
    if (!canvas_ready_) {
        // Fallback to internal RAM if PSRAM sprite allocation failed.
        canvas_.setPsram(false);
        canvas_ready_ = (canvas_.createSprite(kScreenWidth, kScreenHeight) != nullptr);
    }

    backlight_level_ = BacklightLevel::Full;
    vu_meter_.reset();
    last_dynamic_frame_ms_ = 0;
    last_rendered_.reset();
}

void HandsetUi::set_backlight(BacklightLevel level) {
    if (backlight_level_ == level) {
        return;
    }
    const bool was_off = (backlight_level_ == BacklightLevel::Off);
    backlight_level_ = level;
    if (level == BacklightLevel::Off) {
        M5.Display.setBrightness(0);
        M5.Display.sleep();
        return;
    }
    if (was_off) {
        M5.Display.wakeup();
        last_rendered_.reset(); // Force fresh push on wake
    }
    M5.Display.setBrightness(level == BacklightLevel::Full ? config::kDisplayBrightnessAwake
                                                           : config::kDisplayBrightnessDim);
}

void HandsetUi::render(const UiFrame& frame) {
    if (backlight_level_ == BacklightLevel::Off) {
        return;
    }

    const bool is_on_air = (frame.session.phase == UiPhase::OnAir);
    const bool is_transcribing = (frame.session.phase == UiPhase::Transcribing);

    // Rate-limit live animated views (ON AIR VU-meter / Transcribing dots) to ~30 FPS.
    if (is_on_air || is_transcribing) {
        if (last_rendered_.has_value() &&
            last_rendered_->phase == frame.session.phase &&
            static_cast<uint32_t>(frame.now_ms - last_dynamic_frame_ms_) < config::kUiFrameIntervalMs) {
            return;
        }
        last_dynamic_frame_ms_ = frame.now_ms;
    }

    float smooth_vu = 0.0f;
    if (is_on_air) {
        smooth_vu = vu_meter_.update(frame.raw_vu_level);
    } else {
        vu_meter_.reset();
    }

    const uint8_t vu_step =
        is_on_air ? static_cast<uint8_t>(std::lround(smooth_vu * 24.0f)) : 0;
    const uint8_t anim_step =
        is_transcribing ? static_cast<uint8_t>((frame.now_ms / 300U) % 4U) : 0;

    const RenderedState next{
        frame.session.phase,
        frame.connection,
        frame.session.buffering,
        frame.session.muted,
        frame.battery,
        frame.session.elapsed_ms / 1000U,
        vu_step,
        anim_step,
        frame.session.text,
        frame.session.latency_ms,
    };

    if (last_rendered_.has_value() && *last_rendered_ == next) {
        return;
    }
    last_rendered_ = next;

    if (!canvas_ready_) {
        return;
    }

    canvas_.fillScreen(kColorIdleBg);
    draw_top_bar(frame);

    switch (frame.session.phase) {
        case UiPhase::Connecting:
        case UiPhase::Ready:
            draw_idle_body(frame);
            break;
        case UiPhase::OnAir:
            draw_on_air_body(frame, smooth_vu);
            break;
        case UiPhase::Transcribing:
            draw_transcribing_body(frame, anim_step);
            break;
        case UiPhase::Buffered:
            draw_buffered_body(frame);
            break;
        case UiPhase::Result:
            draw_result_body(frame);
            break;
        case UiPhase::Empty:
            draw_notice_body(frame, kColorEmptyBg, kColorYellow, "EMPTY");
            break;
        case UiPhase::Cancelled:
            draw_notice_body(frame, kColorCancelledBg, kColorMutedText, nullptr);
            break;
        case UiPhase::Error:
            draw_notice_body(frame, kColorErrorBg, kColorOrange, "ERROR");
            break;
    }

    canvas_.pushSprite(&M5.Display, 0, 0);
}

void HandsetUi::draw_top_bar(const UiFrame& frame) {
    canvas_.fillRect(0, 0, kScreenWidth, kTopBarHeight, kColorTopBarBg);
    canvas_.drawFastHLine(0, kTopBarHeight, kScreenWidth, kColorDivider);

    // Connection status dot: green = ready, yellow = connecting, red = offline
    canvas_.fillCircle(12, 12, 5, style_for_connection(frame.connection).accent);

    // Mute icon when Chirps are muted
    if (frame.session.muted) {
        draw_mute_icon(26, 6, kColorOrange);
    }

    // Battery percentage (red below 15%) + battery fill & USB-C charging icon
    draw_battery(kScreenWidth - 6, 6, frame.battery);
}

void HandsetUi::draw_mute_icon(int x, int y, uint16_t color) {
    // Speaker body + cone
    canvas_.fillRect(x, y + 4, 3, 5, color);
    canvas_.fillTriangle(x + 3, y + 4, x + 7, y + 1, x + 7, y + 11, color);
    canvas_.fillRect(x + 3, y + 4, 4, 5, color);
    // Diagonal mute slash
    canvas_.drawLine(x - 1, y + 11, x + 11, y + 1, kColorRed);
    canvas_.drawLine(x, y + 11, x + 12, y + 1, kColorRed);
}

void HandsetUi::draw_battery(int right_x, int y, const BatteryStatus& battery) {
    const auto pct = battery.pct;
    const bool charging = battery.usb_power;
    const bool low_battery = pct.has_value() && (*pct < config::kLowBatteryWarningPct);
    const uint16_t text_color = low_battery ? kColorRed : TFT_WHITE;
    const uint16_t fill_color = charging ? kColorYellow : (low_battery ? kColorRed : kColorGreen);

    // Battery outline on the far right (18x10 + 2 px nub)
    const int icon_w = 18;
    const int icon_h = 10;
    const int icon_x = right_x - icon_w - 2;
    const int icon_y = y + 1;
    canvas_.drawRect(icon_x, icon_y, icon_w, icon_h, kColorMutedText);
    canvas_.fillRect(icon_x + icon_w, icon_y + 3, 2, 4, kColorMutedText);

    if (pct.has_value()) {
        const int inner_max = icon_w - 4;
        const int fill_w = (static_cast<int>(*pct) * inner_max + 50) / 100;
        if (fill_w > 0) {
            canvas_.fillRect(icon_x + 2, icon_y + 2, fill_w, icon_h - 4, fill_color);
        }
    }

    int text_right = icon_x - 4;

    // USB-C charging bolt icon to the left of the battery outline
    if (charging) {
        const int bx = text_right - 7;
        const int by = y + 1;
        canvas_.drawLine(bx + 4, by, bx + 1, by + 5, kColorYellow);
        canvas_.drawLine(bx + 1, by + 5, bx + 5, by + 5, kColorYellow);
        canvas_.drawLine(bx + 5, by + 5, bx + 2, by + 10, kColorYellow);
        text_right = bx - 3;
    }

    // Battery percentage text
    char pct_buf[8];
    if (pct.has_value()) {
        std::snprintf(pct_buf, sizeof(pct_buf), "%u%%", static_cast<unsigned>(*pct));
    } else {
        std::snprintf(pct_buf, sizeof(pct_buf), "--%%");
    }

    canvas_.setFont(&fonts::DejaVu12);
    canvas_.setTextDatum(textdatum_t::middle_right);
    canvas_.setTextColor(text_color, kColorTopBarBg);
    canvas_.drawString(pct_buf, text_right, y + 6);
    canvas_.setTextDatum(textdatum_t::top_left);
}

void HandsetUi::draw_wrapped_lines(const std::string& text,
                                   size_t max_chars,
                                   size_t max_lines,
                                   int x,
                                   int start_y,
                                   textdatum_t datum) {
    const auto lines = wrap_utf8_preview(text, max_chars, max_lines);
    canvas_.setFont(&fonts::efontJA_14);
    canvas_.setTextDatum(datum);
    canvas_.setTextColor(TFT_WHITE);

    int y = start_y;
    constexpr int kLineStepPx = 22;
    for (const auto& line : lines) {
        canvas_.drawString(line.c_str(), x, y);
        y += kLineStepPx;
    }
    canvas_.setTextDatum(textdatum_t::top_left);
}

void HandsetUi::draw_idle_body(const UiFrame& frame) {
    canvas_.fillRect(0, kBodyTop, kScreenWidth, kBodyHeight, kColorIdleBg);

    const ConnectionStyle style = style_for_connection(frame.connection);

    // Centered status badge (use DejaVu12 for longer "CONNECTING..." so it stays comfortably inside)
    canvas_.drawRoundRect(8, 56, kScreenWidth - 16, 44, 8, style.accent);
    canvas_.setFont((frame.connection == ConnectionState::Connecting) ? &fonts::DejaVu12
                                                                      : &fonts::DejaVu18);
    canvas_.setTextDatum(textdatum_t::middle_center);
    canvas_.setTextColor(style.accent, kColorIdleBg);
    canvas_.drawString(style.title, kScreenWidth / 2, 78);

    // UTF-8 subtitle
    canvas_.setFont(&fonts::efontJA_14);
    canvas_.setTextColor(TFT_WHITE, kColorIdleBg);
    canvas_.drawString(style.subtitle, kScreenWidth / 2, 126);

    // Compact control legend at the bottom
    canvas_.setFont(&fonts::DejaVu9);
    canvas_.setTextColor(kColorDimText, kColorIdleBg);
    canvas_.drawString("BtnB: Enter / 2x Mute", kScreenWidth / 2, 222);
    canvas_.setTextDatum(textdatum_t::top_left);
}

void HandsetUi::draw_on_air_body(const UiFrame& frame, float smooth_vu) {
    canvas_.fillRect(0, kBodyTop, kScreenWidth, kBodyHeight, kColorOnAirBg);
    // Bold 2 px red frame around the ON AIR body
    canvas_.drawRect(0, kBodyTop, kScreenWidth, kBodyHeight, kColorRed);
    canvas_.drawRect(1, kBodyTop + 1, kScreenWidth - 2, kBodyHeight - 2, kColorRed);

    // Header: live red dot + "ON AIR"
    canvas_.fillCircle(24, 48, 6, kColorRed);
    canvas_.setFont(&fonts::DejaVu18);
    canvas_.setTextDatum(textdatum_t::middle_left);
    canvas_.setTextColor(TFT_WHITE, kColorOnAirBg);
    canvas_.drawString("ON AIR", 38, 49);

    // Show elapsed time and the configured limit, e.g. "01:04 / 120s".
    const uint32_t elapsed_sec =
        std::min<uint32_t>(frame.session.elapsed_ms / 1000U, config::kMaxSessionSeconds);
    char timer_buf[24];
    std::snprintf(timer_buf, sizeof(timer_buf), "%02u:%02u / %us",
                  static_cast<unsigned>(elapsed_sec / 60U),
                  static_cast<unsigned>(elapsed_sec % 60U),
                  static_cast<unsigned>(config::kMaxSessionSeconds));
    canvas_.setFont(&fonts::DejaVu18);
    canvas_.setTextDatum(textdatum_t::middle_center);
    canvas_.setTextColor(TFT_WHITE, kColorOnAirBg);
    canvas_.drawString(timer_buf, kScreenWidth / 2, 86);

    // Thin session cap progress bar
    const int prog_x = 12;
    const int prog_y = 104;
    const int prog_w = kScreenWidth - 24;
    canvas_.fillRect(prog_x, prog_y, prog_w, 3, kColorVuOff);
    const int prog_fill = static_cast<int>(
        (std::min<uint32_t>(frame.session.elapsed_ms, config::kMaxSessionDurationMs) *
         static_cast<uint32_t>(prog_w)) /
        config::kMaxSessionDurationMs);
    if (prog_fill > 0) {
        canvas_.fillRect(prog_x, prog_y, prog_fill, 3, kColorRed);
    }

    // Live ~30 FPS 12-segment VU-meter (green -> yellow -> red)
    const int vu_x = 10;
    const int vu_y = 120;
    const int seg_w = 7;
    const int seg_gap = 3;
    const int seg_h = 34;
    const int lit_count = static_cast<int>(std::lround(smooth_vu * static_cast<float>(kVuSegmentCount)));

    for (int i = 0; i < kVuSegmentCount; ++i) {
        const int sx = vu_x + i * (seg_w + seg_gap);
        const bool lit = (i < lit_count);
        uint16_t color = kColorVuOff;
        if (lit) {
            if (i < 7) {
                color = kColorGreen;
            } else if (i < 10) {
                color = kColorYellow;
            } else {
                color = kColorRed;
            }
        }
        // Subtle ascending height curve across segments for classic VU feel
        const int h = 14 + ((seg_h - 14) * (i + 1)) / kVuSegmentCount;
        const int sy = vu_y + (seg_h - h);
        canvas_.fillRoundRect(sx, sy, seg_w, h, 2, color);
    }

    // Yellow BUFFERING badge when capturing offline / reconnecting
    if (frame.session.buffering) {
        canvas_.fillRoundRect(20, 170, kScreenWidth - 40, 24, 6, kColorYellow);
        canvas_.setFont(&fonts::DejaVu12);
        canvas_.setTextColor(TFT_BLACK, kColorYellow);
        canvas_.drawString("BUFFERING", kScreenWidth / 2, 182);
    }

    canvas_.setFont(&fonts::DejaVu9);
    canvas_.setTextColor(kColorMutedText, kColorOnAirBg);
    canvas_.drawString("BtnB: Cancel", kScreenWidth / 2, 222);
    canvas_.setTextDatum(textdatum_t::top_left);
}

void HandsetUi::draw_transcribing_body(const UiFrame& frame, uint8_t anim_step) {
    canvas_.fillRect(0, kBodyTop, kScreenWidth, kBodyHeight, kColorTranscribingBg);
    canvas_.drawRect(0, kBodyTop, kScreenWidth, kBodyHeight, kColorCyan);

    canvas_.setFont(&fonts::efontJA_14);
    canvas_.setTextDatum(textdatum_t::middle_center);
    canvas_.setTextColor(TFT_WHITE, kColorTranscribingBg);
    canvas_.drawString(frame.session.buffering ? "Awaiting Bridge..." : "Transcribing...",
                       kScreenWidth / 2, 108);

    // 3 animated progress dots
    for (int i = 0; i < 3; ++i) {
        const int dx = (kScreenWidth / 2) + (i - 1) * 18;
        const bool active = (anim_step == static_cast<uint8_t>(i + 1));
        canvas_.fillCircle(dx, 138, active ? 5 : 3, active ? kColorCyan : kColorDivider);
    }

    canvas_.setTextDatum(textdatum_t::top_left);
}

void HandsetUi::draw_buffered_body(const UiFrame& frame) {
    canvas_.fillRect(0, kBodyTop, kScreenWidth, kBodyHeight, kColorTranscribingBg);
    canvas_.setTextDatum(textdatum_t::middle_center);
    canvas_.setFont(&fonts::DejaVu18);
    canvas_.setTextColor(kColorYellow, kColorTranscribingBg);
    canvas_.drawString("SAVED", kScreenWidth / 2, 62);
    canvas_.setFont(&fonts::DejaVu12);
    canvas_.setTextColor(TFT_WHITE, kColorTranscribingBg);
    canvas_.drawString(frame.session.text.c_str(), kScreenWidth / 2, 104);
    if (frame.session.bridge_ready) {
        canvas_.setTextColor(kColorCyan, kColorTranscribingBg);
        canvas_.drawString("BtnA: Send", kScreenWidth / 2, 158);
    }
    canvas_.setTextColor(kColorMutedText, kColorTranscribingBg);
    canvas_.drawString("BtnB: Discard", kScreenWidth / 2, 194);
    canvas_.setTextDatum(textdatum_t::top_left);
}

void HandsetUi::draw_result_body(const UiFrame& frame) {
    canvas_.fillRect(0, kBodyTop, kScreenWidth, kBodyHeight, kColorResultBg);
    canvas_.drawRect(0, kBodyTop, kScreenWidth, kBodyHeight, kColorGreen);

    // Green checkmark + latency_ms header row
    const int cx = 14;
    const int cy = 42;
    canvas_.drawLine(cx, cy + 4, cx + 4, cy + 8, kColorGreen);
    canvas_.drawLine(cx + 1, cy + 4, cx + 5, cy + 8, kColorGreen);
    canvas_.drawLine(cx + 4, cy + 8, cx + 12, cy, kColorGreen);
    canvas_.drawLine(cx + 5, cy + 8, cx + 13, cy, kColorGreen);

    canvas_.setFont(&fonts::DejaVu12);
    canvas_.setTextDatum(textdatum_t::middle_left);
    canvas_.setTextColor(kColorGreen, kColorResultBg);
    canvas_.drawString("DONE", 32, cy + 4);

    char lat_buf[24];
    std::snprintf(lat_buf, sizeof(lat_buf), "%llu ms",
                  static_cast<unsigned long long>(frame.session.latency_ms));
    canvas_.setTextDatum(textdatum_t::middle_right);
    canvas_.setTextColor(kColorMutedText, kColorResultBg);
    canvas_.drawString(lat_buf, kScreenWidth - 8, cy + 4);

    canvas_.drawFastHLine(8, 58, kScreenWidth - 16, kColorDivider);

    // Word-wrapped Swedish UTF-8 preview (åäöÅÄÖ) up to 6 lines with "..." truncation
    draw_wrapped_lines(frame.session.text, kPreviewCharsPerLine, kPreviewMaxLines,
                       8, 66, textdatum_t::top_left);

    canvas_.setFont(&fonts::DejaVu9);
    canvas_.setTextDatum(textdatum_t::middle_center);
    canvas_.setTextColor(kColorDimText, kColorResultBg);
    canvas_.drawString("BtnB: Send Enter", kScreenWidth / 2, 224);
    canvas_.setTextDatum(textdatum_t::top_left);
}

void HandsetUi::draw_notice_body(const UiFrame& frame,
                                 uint16_t bg,
                                 uint16_t accent,
                                 const char* title) {
    canvas_.fillRect(0, kBodyTop, kScreenWidth, kBodyHeight, bg);
    canvas_.drawRect(0, kBodyTop, kScreenWidth, kBodyHeight, accent);

    if (title != nullptr && title[0] != '\0') {
        canvas_.setFont(&fonts::DejaVu18);
        canvas_.setTextDatum(textdatum_t::middle_center);
        canvas_.setTextColor(accent, bg);
        canvas_.drawString(title, kScreenWidth / 2, 68);
        draw_wrapped_lines(frame.session.text, kNoticeCharsPerLine, kNoticeMaxLines,
                           kScreenWidth / 2, 104, textdatum_t::middle_center);
    } else {
        draw_wrapped_lines(frame.session.text, kNoticeCharsPerLine, kNoticeMaxLines,
                           kScreenWidth / 2, 118, textdatum_t::middle_center);
    }
}

} // namespace ptt
