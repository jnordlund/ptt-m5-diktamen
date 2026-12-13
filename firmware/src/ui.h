#pragma once

#include <cstdint>
#include <string>

#include "session_controller.h"

namespace ptt {

// Minimal MVP portrait (135x240) status display for verifying the Handset end-to-end loop.
class HandsetUi {
public:
    void begin();
    void render(const UiSnapshot& snap);

private:
    bool initialized_ = false;
    UiPhase last_phase_ = UiPhase::Connecting;
    bool last_bridge_ready_ = false;
    bool last_buffering_ = false;
    uint32_t last_elapsed_sec_ = UINT32_MAX;
    std::string last_text_;
    uint64_t last_latency_ms_ = 0;
};

} // namespace ptt
