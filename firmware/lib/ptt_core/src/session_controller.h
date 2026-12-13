#pragma once

#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>
#include <vector>

#include "pcm_ring_buffer.h"
#include "protocol.h"

namespace ptt {

enum class UiPhase {
    Connecting,
    Ready,
    OnAir,
    Transcribing,
    Result,
    Empty,
    Error,
};

struct UiSnapshot {
    UiPhase phase = UiPhase::Connecting;
    bool bridge_ready = false;
    bool buffering = false;
    uint32_t elapsed_ms = 0;
    std::string text;
    uint64_t latency_ms = 0;
};

enum class OutboundKind {
    None,
    Text,
    Binary,
};

struct OutboundAction {
    OutboundKind kind = OutboundKind::None;
    bool is_start = false;
    std::string text;
    std::vector<uint8_t> binary;
};

struct SessionConfig {
    uint32_t sample_rate_hz = 16000;
    size_t ws_frame_bytes = 1280;
    uint32_t max_session_ms = 60000;
    size_t max_session_bytes = 1920000;
    uint32_t post_stop_timeout_ms = 10000;
    uint32_t result_display_ms = 4000;
    uint32_t notice_display_ms = 2000;
};

class SessionController {
public:
    explicit SessionController(SessionConfig cfg = {});

    void on_button_a_down(uint32_t now_ms,
                          std::optional<uint8_t> battery_pct,
                          PcmRingBuffer& ring);
    void on_button_a_up(uint32_t now_ms);
    void on_audio_captured(size_t bytes_written, uint32_t now_ms);
    void on_capture_stopped(uint32_t now_ms);

    void on_bridge_event(const BridgeEvent& event, uint32_t now_ms);
    void on_start_send_failed();
    void on_bridge_disconnected(uint32_t now_ms, PcmRingBuffer& ring);

    void tick(uint32_t now_ms, PcmRingBuffer& ring);
    OutboundAction next_outbound(uint32_t now_ms, PcmRingBuffer& ring);

    bool is_capturing() const { return state_ == State::Capturing; }
    bool is_bridge_ready() const { return bridge_ready_; }
    uint64_t active_session_id() const { return session_id_; }
    UiSnapshot ui_snapshot(uint32_t now_ms) const;

private:
    enum class State {
        Idle,
        Capturing,
        StoppingCapture,
        Draining,
        AwaitingResult,
        ShowingResult,
        ShowingEmpty,
        ShowingError,
    };

    void begin_stopping_capture(uint32_t now_ms);
    void begin_draining(uint32_t now_ms);
    void enter_error(const std::string& message, uint32_t now_ms);

    SessionConfig cfg_;
    State state_ = State::Idle;
    bool bridge_ready_ = false;
    uint64_t session_id_ = 0;
    std::optional<uint8_t> session_battery_pct_;
    bool start_sent_ = false;
    bool stop_sent_ = false;
    bool ignore_button_until_release_ = false;

    uint32_t started_at_ms_ = 0;
    uint32_t stopped_at_ms_ = 0;
    uint32_t banner_until_ms_ = 0;
    size_t captured_bytes_ = 0;

    std::string display_text_;
    uint64_t last_latency_ms_ = 0;
};

} // namespace ptt
