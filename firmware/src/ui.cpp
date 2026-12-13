#include "ui.h"

#include <M5Unified.h>
#include <cstdio>

namespace ptt {

namespace {

constexpr int kScreenWidth = 135;
constexpr int kScreenHeight = 240;

struct PhaseStyle {
    uint16_t bg;
    uint16_t accent;
    const char* title;
};

PhaseStyle style_for_phase(UiPhase phase) {
    switch (phase) {
        case UiPhase::Connecting:
            return {TFT_BLACK, TFT_YELLOW, "ANSLUTER..."};
        case UiPhase::Ready:
            return {TFT_BLACK, TFT_GREEN, "REDO"};
        case UiPhase::OnAir:
            return {M5.Display.color565(64, 0, 0), TFT_RED, "ON AIR"};
        case UiPhase::Transcribing:
            return {M5.Display.color565(0, 24, 56), TFT_CYAN, "Transkriberar"};
        case UiPhase::Result:
            return {M5.Display.color565(0, 44, 16), TFT_GREEN, "KLAR"};
        case UiPhase::Empty:
            return {M5.Display.color565(48, 36, 0), TFT_YELLOW, "TOMT"};
        case UiPhase::Cancelled:
            return {M5.Display.color565(40, 24, 48), TFT_LIGHTGREY, "AVBRUTEN"};
        case UiPhase::Error:
            return {M5.Display.color565(64, 12, 0), TFT_ORANGE, "FEL"};
    }
    return {TFT_BLACK, TFT_WHITE, ""};
}

} // namespace

void HandsetUi::begin() {
    M5.Display.setRotation(0); // Portrait 135x240
    M5.Display.setTextWrap(true, true);
    M5.Display.setFont(&fonts::DejaVu12);
    M5.Display.fillScreen(TFT_BLACK);
    last_rendered_.reset();
}

void HandsetUi::render(const UiSnapshot& snap) {
    const RenderedState next{
        snap.phase,
        snap.bridge_ready,
        snap.buffering,
        snap.muted,
        snap.elapsed_ms / 1000,
        snap.text,
        snap.latency_ms,
    };
    if (last_rendered_.has_value() && *last_rendered_ == next) {
        return;
    }
    last_rendered_ = next;

    const PhaseStyle style = style_for_phase(snap.phase);

    M5.Display.startWrite();
    M5.Display.fillScreen(style.bg);
    M5.Display.drawRect(0, 0, kScreenWidth, kScreenHeight, style.accent);
    M5.Display.fillCircle(12, 14, 5, snap.bridge_ready ? TFT_GREEN : TFT_YELLOW);
    if (snap.muted) {
        M5.Display.setFont(&fonts::DejaVu12);
        M5.Display.setTextColor(TFT_LIGHTGREY, style.bg);
        M5.Display.setCursor(86, 8);
        M5.Display.print("TYST");
    }

    M5.Display.setFont(&fonts::DejaVu18);
    M5.Display.setTextColor(style.accent, style.bg);
    M5.Display.setCursor(8, 34);
    M5.Display.println(style.title);

    M5.Display.setFont(&fonts::DejaVu12);
    M5.Display.setTextColor(TFT_WHITE, style.bg);
    M5.Display.setCursor(8, 72);

    switch (snap.phase) {
        case UiPhase::Connecting:
            M5.Display.println("Soker Bridge...");
            break;
        case UiPhase::Ready:
            M5.Display.println("Hall BtnA och prata");
            break;
        case UiPhase::OnAir: {
            char timer_buf[24];
            std::snprintf(timer_buf, sizeof(timer_buf), "00:%02u / 60s",
                          static_cast<unsigned>(next.elapsed_sec));
            M5.Display.println(timer_buf);
            if (snap.buffering) {
                M5.Display.setTextColor(TFT_YELLOW, style.bg);
                M5.Display.setCursor(8, 100);
                M5.Display.println("BUFFRAR...");
            }
            break;
        }
        case UiPhase::Transcribing:
            M5.Display.println(snap.buffering ? "Vantar pa Bridge..." : "Bearbetar tal...");
            break;
        case UiPhase::Result: {
            char lat_buf[24];
            std::snprintf(lat_buf, sizeof(lat_buf), "%llu ms",
                          static_cast<unsigned long long>(snap.latency_ms));
            M5.Display.setTextColor(TFT_LIGHTGREY, style.bg);
            M5.Display.println(lat_buf);
            M5.Display.setTextColor(TFT_WHITE, style.bg);
            M5.Display.setCursor(8, 96);
            M5.Display.println(snap.text.c_str());
            break;
        }
        case UiPhase::Empty:
        case UiPhase::Cancelled:
        case UiPhase::Error:
            M5.Display.println(snap.text.c_str());
            break;
    }

    M5.Display.endWrite();
}

} // namespace ptt
