#include "ui.h"

#include <M5Unified.h>
#include <cstdio>

namespace ptt {

namespace {

constexpr int kScreenWidth = 135;
constexpr int kScreenHeight = 240;

} // namespace

void HandsetUi::begin() {
    M5.Display.setRotation(0); // Portrait 135x240
    M5.Display.setTextWrap(true, true);
    M5.Display.setFont(&fonts::DejaVu12);
    M5.Display.fillScreen(TFT_BLACK);
    initialized_ = false;
}

void HandsetUi::render(const UiSnapshot& snap) {
    const uint32_t elapsed_sec = snap.elapsed_ms / 1000;
    if (initialized_ &&
        snap.phase == last_phase_ &&
        snap.bridge_ready == last_bridge_ready_ &&
        snap.buffering == last_buffering_ &&
        elapsed_sec == last_elapsed_sec_ &&
        snap.text == last_text_ &&
        snap.latency_ms == last_latency_ms_) {
        return;
    }

    initialized_ = true;
    last_phase_ = snap.phase;
    last_bridge_ready_ = snap.bridge_ready;
    last_buffering_ = snap.buffering;
    last_elapsed_sec_ = elapsed_sec;
    last_text_ = snap.text;
    last_latency_ms_ = snap.latency_ms;

    uint16_t bg = TFT_BLACK;
    uint16_t accent = TFT_WHITE;
    const char* title = "";

    switch (snap.phase) {
        case UiPhase::Connecting:
            bg = TFT_BLACK;
            accent = TFT_YELLOW;
            title = "ANSLUTER...";
            break;
        case UiPhase::Ready:
            bg = TFT_BLACK;
            accent = TFT_GREEN;
            title = "REDO";
            break;
        case UiPhase::OnAir:
            bg = M5.Display.color565(64, 0, 0);
            accent = TFT_RED;
            title = "ON AIR";
            break;
        case UiPhase::Transcribing:
            bg = M5.Display.color565(0, 24, 56);
            accent = TFT_CYAN;
            title = "Transkriberar";
            break;
        case UiPhase::Result:
            bg = M5.Display.color565(0, 44, 16);
            accent = TFT_GREEN;
            title = "KLAR";
            break;
        case UiPhase::Empty:
            bg = M5.Display.color565(48, 36, 0);
            accent = TFT_YELLOW;
            title = "TOMT";
            break;
        case UiPhase::Error:
            bg = M5.Display.color565(64, 12, 0);
            accent = TFT_ORANGE;
            title = "FEL";
            break;
    }

    M5.Display.startWrite();
    M5.Display.fillScreen(bg);
    M5.Display.drawRect(0, 0, kScreenWidth, kScreenHeight, accent);

    // Simple status dot in top-left
    M5.Display.fillCircle(12, 14, 5, snap.bridge_ready ? TFT_GREEN : TFT_YELLOW);

    // Phase title
    M5.Display.setFont(&fonts::DejaVu18);
    M5.Display.setTextColor(accent, bg);
    M5.Display.setCursor(8, 34);
    M5.Display.println(title);

    M5.Display.setFont(&fonts::DejaVu12);
    M5.Display.setTextColor(TFT_WHITE, bg);
    M5.Display.setCursor(8, 72);

    if (snap.phase == UiPhase::Connecting) {
        M5.Display.println("Soker Bridge...");
    } else if (snap.phase == UiPhase::Ready) {
        M5.Display.println("Hall BtnA och prata");
    } else if (snap.phase == UiPhase::OnAir) {
        char timer_buf[24];
        std::snprintf(timer_buf, sizeof(timer_buf), "00:%02u / 60s",
                      static_cast<unsigned>(elapsed_sec));
        M5.Display.println(timer_buf);
        if (snap.buffering) {
            M5.Display.setTextColor(TFT_YELLOW, bg);
            M5.Display.setCursor(8, 100);
            M5.Display.println("BUFFRAR...");
        }
    } else if (snap.phase == UiPhase::Transcribing) {
        M5.Display.println(snap.buffering ? "Vantar pa Bridge..." : "Bearbetar tal...");
    } else if (snap.phase == UiPhase::Result) {
        char lat_buf[24];
        std::snprintf(lat_buf, sizeof(lat_buf), "%llu ms",
                      static_cast<unsigned long long>(snap.latency_ms));
        M5.Display.setTextColor(TFT_LIGHTGREY, bg);
        M5.Display.println(lat_buf);
        M5.Display.setTextColor(TFT_WHITE, bg);
        M5.Display.setCursor(8, 96);
        M5.Display.println(snap.text.c_str());
    } else {
        M5.Display.println(snap.text.c_str());
    }

    M5.Display.endWrite();
}

} // namespace ptt
