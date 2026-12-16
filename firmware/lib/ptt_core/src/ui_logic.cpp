#include "ui_logic.h"

#include <algorithm>
#include <cmath>

namespace ptt {

namespace {

size_t utf8_char_len(unsigned char lead) {
    if ((lead & 0x80U) == 0) return 1;
    if ((lead & 0xE0U) == 0xC0U) return 2;
    if ((lead & 0xF0U) == 0xE0U) return 3;
    if ((lead & 0xF8U) == 0xF0U) return 4;
    return 1;
}

std::string utf8_slice_codepoints(const std::string& s, size_t start_byte, size_t max_cp,
                                  size_t* next_byte_out) {
    size_t pos = start_byte;
    size_t count = 0;
    while (pos < s.size() && count < max_cp) {
        const size_t step = std::min(utf8_char_len(static_cast<unsigned char>(s[pos])),
                                     s.size() - pos);
        pos += step;
        ++count;
    }
    if (next_byte_out != nullptr) {
        *next_byte_out = pos;
    }
    return s.substr(start_byte, pos - start_byte);
}

void rtrim_spaces(std::string& s) {
    while (!s.empty() && s.back() == ' ') {
        s.pop_back();
    }
}

} // namespace

size_t utf8_codepoint_count(const std::string& text) {
    size_t count = 0;
    size_t pos = 0;
    while (pos < text.size()) {
        const size_t step = std::min(utf8_char_len(static_cast<unsigned char>(text[pos])),
                                     text.size() - pos);
        pos += step;
        ++count;
    }
    return count;
}

std::vector<std::string> wrap_utf8_preview(const std::string& text,
                                           size_t max_chars_per_line,
                                           size_t max_lines) {
    if (text.empty() || max_chars_per_line == 0 || max_lines == 0) {
        return {};
    }

    std::vector<std::string> lines;
    std::string current;
    size_t current_cp = 0;

    auto flush_line = [&]() {
        if (!current.empty()) {
            lines.push_back(current);
            current.clear();
            current_cp = 0;
        }
    };

    size_t i = 0;
    while (i < text.size()) {
        if (text[i] == '\n') {
            flush_line();
            ++i;
            continue;
        }
        if (text[i] == ' ' || text[i] == '\t' || text[i] == '\r') {
            ++i;
            continue;
        }

        const size_t word_start = i;
        while (i < text.size() && text[i] != ' ' && text[i] != '\t' &&
               text[i] != '\r' && text[i] != '\n') {
            ++i;
        }
        const std::string word = text.substr(word_start, i - word_start);
        const size_t word_cp = utf8_codepoint_count(word);

        if (current_cp == 0 && word_cp <= max_chars_per_line) {
            current = word;
            current_cp = word_cp;
        } else if (current_cp > 0 && current_cp + 1 + word_cp <= max_chars_per_line) {
            current.push_back(' ');
            current += word;
            current_cp += 1 + word_cp;
        } else {
            flush_line();
            if (word_cp <= max_chars_per_line) {
                current = word;
                current_cp = word_cp;
            } else {
                // Hard-wrap an overlong single word on UTF-8 codepoint boundaries.
                size_t byte_pos = 0;
                while (byte_pos < word.size()) {
                    size_t next_pos = byte_pos;
                    std::string piece =
                        utf8_slice_codepoints(word, byte_pos, max_chars_per_line, &next_pos);
                    byte_pos = next_pos;
                    if (byte_pos < word.size()) {
                        lines.push_back(std::move(piece));
                    } else {
                        current_cp = utf8_codepoint_count(piece);
                        current = std::move(piece);
                    }
                }
            }
        }
    }
    flush_line();

    if (lines.size() > max_lines) {
        lines.resize(max_lines);
        std::string& last = lines.back();
        if (max_chars_per_line <= 3) {
            last.assign(max_chars_per_line, '.');
        } else {
            const size_t budget = max_chars_per_line - 3;
            if (utf8_codepoint_count(last) > budget) {
                last = utf8_slice_codepoints(last, 0, budget, nullptr);
            }
            rtrim_spaces(last);
            last += "...";
        }
    }

    return lines;
}

BacklightController::BacklightController(uint32_t dim_after_ms, uint32_t off_after_ms)
    : dim_after_ms_(dim_after_ms), off_after_ms_(off_after_ms) {}

void BacklightController::reset_at_boot(uint32_t now_ms) {
    on_activity(now_ms);
}

void BacklightController::on_activity(uint32_t now_ms) {
    level_ = BacklightLevel::Full;
    last_activity_ms_ = now_ms;
}

bool BacklightController::on_user_wake(uint32_t now_ms) {
    const bool was_awake = is_awake();
    on_activity(now_ms);
    return was_awake;
}

void BacklightController::tick(uint32_t now_ms, bool is_idle) {
    if (!is_idle) {
        on_activity(now_ms);
        return;
    }
    // Once off, stay off until the next activity (also guards the millis() wrap).
    if (level_ == BacklightLevel::Off) {
        return;
    }
    const uint32_t idle_for_ms = now_ms - last_activity_ms_;
    if (idle_for_ms >= off_after_ms_) {
        level_ = BacklightLevel::Off;
    } else if (idle_for_ms >= dim_after_ms_) {
        level_ = BacklightLevel::Dim;
    }
}

BatteryLevelFilter::BatteryLevelFilter(uint32_t settle_ms, float smoothing, float usb_dead_band)
    : settle_ms_(settle_ms), smoothing_(smoothing), usb_dead_band_(usb_dead_band) {}

std::optional<uint8_t> BatteryLevelFilter::update(std::optional<uint8_t> raw_pct, bool usb_power,
                                                  uint32_t now_ms) {
    if (!raw_pct.has_value()) {
        return displayed_;
    }
    const float raw = static_cast<float>(std::min<uint8_t>(*raw_pct, 100));
    if (!first_sample_ms_.has_value()) {
        first_sample_ms_ = now_ms;
        smoothed_ = raw;
        displayed_ = static_cast<uint8_t>(raw);
        return displayed_;
    }

    smoothed_ += smoothing_ * (raw - smoothed_);
    const auto candidate = static_cast<uint8_t>(std::clamp(smoothed_ + 0.5f, 0.0f, 100.0f));
    if (static_cast<uint32_t>(now_ms - *first_sample_ms_) < settle_ms_) {
        // Boot sag still settling: follow the reading both ways rather than lock in the peak.
        displayed_ = candidate;
    } else if (!usb_power) {
        displayed_ = std::min(*displayed_, candidate);
    } else if (std::fabs(smoothed_ - static_cast<float>(*displayed_)) >= usb_dead_band_) {
        displayed_ = candidate;
    }
    return displayed_;
}

} // namespace ptt
