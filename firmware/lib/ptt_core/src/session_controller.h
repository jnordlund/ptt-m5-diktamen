#pragma once

#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>
#include <vector>

#include "chirp_policy.h"
#include "pcm_ring_buffer.h"
#include "protocol.h"

namespace ptt {

enum class UiPhase {
    Connecting,
    Ready,
    OnAir,
    Transcribing,
    Buffered,
    Result,
    Empty,
    Cancelled,
    Error,
};

struct UiSnapshot {
    UiPhase phase = UiPhase::Connecting;
    bool bridge_ready = false;
    bool buffering = false;
    bool muted = false;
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
    uint64_t boot_id = 0;
    uint32_t sample_rate_hz = 16000;
    size_t ws_frame_bytes = 1280;
    uint32_t max_session_ms = 120000;
    size_t max_session_bytes = 3840000;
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
    void on_button_b_down(uint32_t now_ms, PcmRingBuffer& ring);
    bool on_button_b_single_click(bool screen_awake);
    bool on_button_b_double_click();
    void set_muted(bool muted);
    bool is_muted() const { return muted_; }
    void on_audio_captured(size_t bytes_written, uint32_t now_ms);
    void on_capture_start_failed(uint32_t now_ms, PcmRingBuffer& ring);
    void on_capture_stopped(uint32_t now_ms);

    void on_bridge_event(const BridgeEvent& event, uint32_t now_ms);
    void on_bridge_disconnected(uint32_t now_ms, PcmRingBuffer& ring);

    void tick(uint32_t now_ms, PcmRingBuffer& ring);
    OutboundAction next_outbound(uint32_t now_ms, PcmRingBuffer& ring);
    ChirpKind take_pending_chirp();

    bool is_buffered() const { return state_ == State::Buffered; }
    bool is_capturing() const { return state_ == State::Capturing; }
    bool is_bridge_ready() const { return bridge_ready_; }
    // Idle with nothing queued for the Bridge, regardless of whether the Bridge is reachable.
    bool is_quiescent() const {
        return state_ == State::Idle && !pending_enter_ && !pending_cancel_session_id_.has_value();
    }
    bool is_idle_for_power_save() const {
        return state_ == State::Idle && bridge_ready_ && !pending_enter_ &&
               !pending_cancel_session_id_.has_value();
    }
    uint64_t active_session_id() const { return session_id_; }
    UiSnapshot ui_snapshot(uint32_t now_ms) const;

private:
    enum class State {
        Idle,
        Capturing,
        StoppingCapture,
        Draining,
        AwaitingResult,
        Buffered,
        ShowingResult,
        ShowingEmpty,
        ShowingCancelled,
        ShowingError,
    };

    bool needs_delivery_check() const;
    void begin_stopping_capture(uint32_t now_ms);
    void begin_draining(uint32_t now_ms);
    void enter_error(const std::string& message, uint32_t now_ms);
    void queue_chirp(ChirpKind kind);

    SessionConfig cfg_;
    State state_ = State::Idle;
    bool bridge_ready_ = false;
    uint64_t session_id_ = 0;
    std::optional<uint8_t> session_battery_pct_;
    bool start_sent_ = false;
    size_t send_offset_ = 0;
    std::optional<uint64_t> bridge_id_;
    std::optional<uint64_t> stop_bridge_id_;
    bool unconfirmed_stop_ = false;
    bool ignore_button_until_release_ = false;

    uint32_t started_at_ms_ = 0;
    uint32_t stopped_at_ms_ = 0;
    uint32_t banner_until_ms_ = 0;
    size_t captured_bytes_ = 0;

    std::optional<uint64_t> pending_cancel_session_id_;
    bool pending_enter_ = false;
    bool suppress_next_btn_b_click_ = false;
    ChirpKind pending_chirp_ = ChirpKind::None;
    bool muted_ = false;

    std::string display_text_;
    uint64_t last_latency_ms_ = 0;
};

} // namespace ptt
