#pragma once

// Diagnostic-only main-loop profiler (built with -DPTT_POWER_DIAG=1).
// Accumulates busy time per loop section so the [diag] log shows where loopTask CPU goes.

#if PTT_POWER_DIAG

#include <Arduino.h>

#include <cstdint>

namespace ptt::diag {

enum class LoopSection : uint8_t { Update, Buttons, Tick, Ui, Chirp, Count };

class LoopProfiler {
public:
    void begin_iteration() {
        iteration_start_us_ = micros();
        mark_us_ = iteration_start_us_;
    }

    void mark(LoopSection section) {
        const uint32_t now_us = micros();
        section_us_[static_cast<size_t>(section)] += now_us - mark_us_;
        mark_us_ = now_us;
    }

    void end_iteration(bool deep_idle) {
        const uint32_t busy_us = micros() - iteration_start_us_;
        total_busy_us_ += busy_us;
        if (busy_us > max_busy_us_) {
            max_busy_us_ = busy_us;
        }
        ++iterations_;
        if (deep_idle) {
            ++deep_idle_iterations_;
        }
    }

    void report_and_reset(uint32_t window_ms) {
        if (iterations_ == 0 || window_ms == 0) {
            return;
        }
        static constexpr const char* kNames[] = {"update", "buttons", "tick", "ui", "chirp"};
        Serial.printf("[diag] loop: %.1f it/s, deep_idle %u%%, busy avg %u us / max %u us, %.1f%% of core\n",
                      static_cast<double>(iterations_) * 1000.0 / window_ms,
                      static_cast<unsigned>((deep_idle_iterations_ * 100U) / iterations_),
                      static_cast<unsigned>(total_busy_us_ / iterations_),
                      static_cast<unsigned>(max_busy_us_),
                      static_cast<double>(total_busy_us_) / (window_ms * 10.0));
        Serial.print("[diag] loop avg us:");
        for (size_t i = 0; i < static_cast<size_t>(LoopSection::Count); ++i) {
            Serial.printf(" %s=%u", kNames[i], static_cast<unsigned>(section_us_[i] / iterations_));
            section_us_[i] = 0;
        }
        Serial.println();
        iterations_ = 0;
        deep_idle_iterations_ = 0;
        total_busy_us_ = 0;
        max_busy_us_ = 0;
    }

private:
    uint32_t iteration_start_us_ = 0;
    uint32_t mark_us_ = 0;
    uint64_t section_us_[static_cast<size_t>(LoopSection::Count)] = {};
    uint64_t total_busy_us_ = 0;
    uint32_t max_busy_us_ = 0;
    uint32_t iterations_ = 0;
    uint32_t deep_idle_iterations_ = 0;
};

} // namespace ptt::diag

#define PTT_PROF(call) g_loop_profiler.call
#else
#define PTT_PROF(call) \
    do {               \
    } while (0)
#endif
