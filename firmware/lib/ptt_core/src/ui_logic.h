#pragma once

#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>
#include <vector>

namespace ptt {

// Counts UTF-8 codepoints (so multi-byte Swedish åäöÅÄÖ each count as 1).
size_t utf8_codepoint_count(const std::string& text);

// Word-wraps UTF-8 text into at most max_lines of max_chars_per_line codepoints,
// ellipsizing cleanly with "..." on the final line if text overflows.
std::vector<std::string> wrap_utf8_preview(const std::string& text,
                                           size_t max_chars_per_line,
                                           size_t max_lines);

// Controls Handset backlight sleep (15 s idle, even on USB-C) and short 5 s wake on BtnB.
class BacklightController {
public:
    explicit BacklightController(uint32_t idle_timeout_ms = 15000,
                                 uint32_t wake_duration_ms = 5000);

    void reset_at_boot(uint32_t now_ms);

    // Call whenever an active interaction occurs (BtnA, state transition, etc.).
    void on_activity(uint32_t now_ms);

    // Call on BtnB wake interaction. Returns whether the screen was ALREADY awake
    // (false means it was asleep and is now woken for wake_duration_ms).
    bool on_user_wake(uint32_t now_ms);

    // Advances the sleep timer; stays awake whenever is_idle is false.
    void tick(uint32_t now_ms, bool is_idle);

    bool is_awake() const { return awake_; }

private:
    uint32_t idle_timeout_ms_;
    uint32_t wake_duration_ms_;
    bool awake_ = true;
    uint32_t sleep_at_ms_ = 0;
};

// Stabilises the voltage-derived battery percentage for display. Measured on the StickS3:
// - Right after boot the cell still carries surface charge (higher still after charging
//   while powered off) and sags several percent within seconds once Wi-Fi and the screen
//   load it, so during that settling window the shown value follows the reading both ways.
// - After that, on battery the shown value only moves down, so load spikes never make it bounce.
// - On USB-C the charger's CHG_STAT flickers and the running Handset can drain the cell
//   before the charger restarts, so the level may go either way: it is smoothed and only
//   moves once the smoothed reading leaves a dead band around the shown value.
class BatteryLevelFilter {
public:
    explicit BatteryLevelFilter(uint32_t settle_ms = 20000, float smoothing = 0.2f,
                                float usb_dead_band = 1.5f);

    // Feeds one raw sample (nullopt = unreadable) and returns the percentage to show
    // (nullopt until the first readable sample).
    std::optional<uint8_t> update(std::optional<uint8_t> raw_pct, bool usb_power, uint32_t now_ms);

    std::optional<uint8_t> displayed() const { return displayed_; }

private:
    uint32_t settle_ms_;
    float smoothing_;
    float usb_dead_band_;
    std::optional<uint32_t> first_sample_ms_;
    float smoothed_ = 0.0f;
    std::optional<uint8_t> displayed_;
};

} // namespace ptt
