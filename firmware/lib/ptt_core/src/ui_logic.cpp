#include "ui_logic.h"

#include <algorithm>
#include <cmath>

namespace ptt {

namespace {

constexpr float kVuFloorDb = -32.0f;   // Calibrated to StickS3 MEMS quiet-room floor (~0.025 RMS)
constexpr float kVuCeilingDb = -4.0f;  // Calibrated for expressive soft/normal speech (~0.16..0.63 RMS)
constexpr float kVuAttackAlpha = 0.80f;
constexpr float kVuDecayFactor = 0.78f;

float clamp_unit(float v) {
    return std::max(0.0f, std::min(1.0f, v));
}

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

float compute_vu_level(const int16_t* samples, size_t sample_count) {
    if (samples == nullptr || sample_count == 0) {
        return 0.0f;
    }

    double sum_sq = 0.0;
    for (size_t i = 0; i < sample_count; ++i) {
        const double norm = static_cast<double>(samples[i]) / 32768.0;
        sum_sq += norm * norm;
    }
    const double rms = std::sqrt(sum_sq / static_cast<double>(sample_count));
    if (rms <= 1e-6) {
        return 0.0f;
    }

    const float db = static_cast<float>(20.0 * std::log10(rms));
    const float scaled = (db - kVuFloorDb) / (kVuCeilingDb - kVuFloorDb);
    return clamp_unit(scaled);
}

float VuMeter::update(float target_level) {
    const float clamped = clamp_unit(target_level);
    if (clamped >= level_) {
        level_ = level_ + kVuAttackAlpha * (clamped - level_);
    } else {
        level_ = std::max(clamped, level_ * kVuDecayFactor);
        if (level_ < 0.01f) {
            level_ = 0.0f;
        }
    }
    return level_;
}

BacklightController::BacklightController(uint32_t idle_timeout_ms, uint32_t wake_duration_ms)
    : idle_timeout_ms_(idle_timeout_ms), wake_duration_ms_(wake_duration_ms) {}

void BacklightController::reset_at_boot(uint32_t now_ms) {
    on_activity(now_ms);
}

void BacklightController::on_activity(uint32_t now_ms) {
    awake_ = true;
    sleep_at_ms_ = now_ms + idle_timeout_ms_;
}

bool BacklightController::on_user_wake(uint32_t now_ms) {
    const bool was_awake = awake_;
    awake_ = true;
    sleep_at_ms_ = now_ms + (was_awake ? idle_timeout_ms_ : wake_duration_ms_);
    return was_awake;
}

void BacklightController::tick(uint32_t now_ms, bool is_idle) {
    if (!is_idle) {
        on_activity(now_ms);
        return;
    }
    if (awake_ && static_cast<int32_t>(now_ms - sleep_at_ms_) >= 0) {
        awake_ = false;
    }
}

} // namespace ptt
