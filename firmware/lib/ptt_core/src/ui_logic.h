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

// Stabilises the voltage-derived battery percentage for display. On USB-C the charge
// current makes raw readings jump several percent between samples, so samples are
// exponentially smoothed and the shown value only moves in the direction implied by
// the charging state (up while charging, down while discharging).
class BatteryLevelFilter {
public:
    explicit BatteryLevelFilter(float smoothing = 0.2f);

    // Feeds one raw sample (nullopt = unreadable) and returns the percentage to show.
    std::optional<uint8_t> update(std::optional<uint8_t> raw_pct, bool charging);

    std::optional<uint8_t> displayed() const { return displayed_; }

private:
    float smoothing_;
    float smoothed_ = 0.0f;
    std::optional<uint8_t> displayed_;
};

} // namespace ptt
