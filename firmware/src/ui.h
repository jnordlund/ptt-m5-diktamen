#pragma once

#include <cstdint>
#include <optional>
#include <string>

#include "session_controller.h"

namespace ptt {

// Minimal MVP portrait (135x240) status display for verifying the Handset end-to-end loop.
class HandsetUi {
public:
    void begin();
    void render(const UiSnapshot& snap);

private:
    struct RenderedState {
        UiPhase phase = UiPhase::Connecting;
        bool bridge_ready = false;
        bool buffering = false;
        bool muted = false;
        uint32_t elapsed_sec = 0;
        std::string text;
        uint64_t latency_ms = 0;

        bool operator==(const RenderedState& other) const {
            return phase == other.phase &&
                   bridge_ready == other.bridge_ready &&
                   buffering == other.buffering &&
                   muted == other.muted &&
                   elapsed_sec == other.elapsed_sec &&
                   text == other.text &&
                   latency_ms == other.latency_ms;
        }
    };

    std::optional<RenderedState> last_rendered_;
};

} // namespace ptt
