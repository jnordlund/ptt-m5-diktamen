#include "session_controller.h"

namespace ptt {

namespace {

constexpr uint8_t kExpectedProtocolVersion = 1;
constexpr const char* kNoContactMessage = "No connection";
constexpr const char* kBridgeErrorMessage = "Bridge error";
constexpr const char* kCancelledMessage = "Cancelled";
constexpr const char* kCaptureStartErrorMessage = "Audio error";

bool elapsed_since(uint32_t now_ms, uint32_t start_ms, uint32_t duration_ms) {
    return static_cast<uint32_t>(now_ms - start_ms) >= duration_ms;
}

const char* empty_reason_label(EmptyReason reason) {
    switch (reason) {
        case EmptyReason::Silence:
            return "Silence";
        case EmptyReason::TooShort:
            return "Too short";
        case EmptyReason::Blank:
        case EmptyReason::Unknown:
            return "No speech";
    }
    return "No speech";
}

} // namespace

SessionController::SessionController(SessionConfig cfg) : cfg_(cfg) {}

void SessionController::on_button_a_down(uint32_t now_ms,
                                         std::optional<uint8_t> battery_pct,
                                         PcmRingBuffer& ring) {
    if (ignore_button_until_release_ ||
        state_ == State::Capturing ||
        state_ == State::StoppingCapture ||
        state_ == State::Draining) {
        return;
    }

    ring.discard();
    ++session_id_;
    session_battery_pct_ = battery_pct;
    start_sent_ = false;
    stop_sent_ = false;
    pending_enter_ = false;
    started_at_ms_ = now_ms;
    stopped_at_ms_ = 0;
    captured_bytes_ = 0;
    display_text_.clear();
    last_latency_ms_ = 0;
    state_ = State::Capturing;
    queue_chirp(ChirpKind::Start);
}

void SessionController::on_button_a_up(uint32_t now_ms) {
    ignore_button_until_release_ = false;
    if (state_ == State::Capturing) {
        begin_draining(now_ms);
        queue_chirp(ChirpKind::Stop);
    } else if (state_ == State::StoppingCapture) {
        begin_draining(now_ms);
    }
}

void SessionController::on_button_b_down(uint32_t now_ms, PcmRingBuffer& ring) {
    if (state_ != State::Capturing && state_ != State::StoppingCapture) {
        // Any fresh BtnB press outside capture starts a new intentional interaction,
        // clearing any leftover hold-cancel suppression so the next click isn't eaten.
        suppress_next_btn_b_click_ = false;
        return;
    }

    ring.discard();
    if (start_sent_) {
        pending_cancel_session_id_ = session_id_;
    }
    ignore_button_until_release_ = true;
    suppress_next_btn_b_click_ = true;
    display_text_ = kCancelledMessage;
    last_latency_ms_ = 0;
    banner_until_ms_ = now_ms + cfg_.notice_display_ms;
    state_ = State::ShowingCancelled;
    queue_chirp(ChirpKind::Cancel);
}

bool SessionController::on_button_b_single_click(bool screen_awake) {
    if (suppress_next_btn_b_click_) {
        suppress_next_btn_b_click_ = false;
        return false;
    }
    if (!screen_awake || !bridge_ready_) {
        return false;
    }
    if (state_ == State::Capturing || state_ == State::StoppingCapture) {
        return false;
    }
    pending_enter_ = true;
    return true;
}

bool SessionController::on_button_b_double_click() {
    if (state_ != State::Idle) {
        return false;
    }
    set_muted(!muted_);
    return true;
}

void SessionController::set_muted(bool muted) {
    muted_ = muted;
    if (muted_) {
        pending_chirp_ = ChirpKind::None;
    }
}

void SessionController::on_audio_captured(size_t bytes_written, uint32_t now_ms) {
    if (state_ != State::Capturing) {
        return;
    }
    captured_bytes_ += bytes_written;
    if (captured_bytes_ >= cfg_.max_session_bytes ||
        elapsed_since(now_ms, started_at_ms_, cfg_.max_session_ms)) {
        begin_stopping_capture(now_ms);
    }
}

void SessionController::on_capture_start_failed(uint32_t now_ms, PcmRingBuffer& ring) {
    if (state_ != State::Capturing && state_ != State::StoppingCapture) {
        return;
    }
    ring.discard();
    if (start_sent_) {
        pending_cancel_session_id_ = session_id_;
    }
    ignore_button_until_release_ = true;
    enter_error(kCaptureStartErrorMessage, now_ms);
}

void SessionController::on_capture_stopped(uint32_t now_ms) {
    if (state_ == State::StoppingCapture) {
        begin_draining(now_ms);
    }
}

void SessionController::on_bridge_event(const BridgeEvent& event, uint32_t now_ms) {
    switch (event.type) {
        case BridgeEventType::Hello:
            bridge_ready_ = event.ready && (event.protocol_version == kExpectedProtocolVersion);
            return;

        case BridgeEventType::Result:
            if (state_ == State::AwaitingResult &&
                event.session_id.has_value() &&
                *event.session_id == session_id_) {
                display_text_ = event.text;
                last_latency_ms_ = event.latency_ms;
                banner_until_ms_ = now_ms + cfg_.result_display_ms;
                state_ = State::ShowingResult;
            }
            return;

        case BridgeEventType::Empty:
            if (state_ == State::AwaitingResult &&
                event.session_id.has_value() &&
                *event.session_id == session_id_) {
                display_text_ = empty_reason_label(event.empty_reason);
                last_latency_ms_ = 0;
                banner_until_ms_ = now_ms + cfg_.notice_display_ms;
                state_ = State::ShowingEmpty;
            }
            return;

        case BridgeEventType::Error:
            if (!event.session_id.has_value() || *event.session_id == session_id_) {
                const std::string label =
                    !event.error_message.empty() ? event.error_message : event.error_code;
                enter_error(label.empty() ? kBridgeErrorMessage : label, now_ms);
            }
            return;
    }
}

void SessionController::on_start_send_failed() {
    start_sent_ = false;
}

void SessionController::on_bridge_disconnected(uint32_t now_ms, PcmRingBuffer& ring) {
    bridge_ready_ = false;
    pending_cancel_session_id_.reset();
    pending_enter_ = false;
    if (state_ == State::AwaitingResult) {
        ring.discard();
        enter_error(kNoContactMessage, now_ms);
        return;
    }
    if ((state_ == State::Capturing ||
         state_ == State::StoppingCapture ||
         state_ == State::Draining) &&
        start_sent_) {
        const bool was_holding = (state_ == State::Capturing || state_ == State::StoppingCapture);
        ring.discard();
        enter_error(kNoContactMessage, now_ms);
        if (was_holding) {
            ignore_button_until_release_ = true;
        }
    }
}

void SessionController::tick(uint32_t now_ms, PcmRingBuffer& ring) {
    if (state_ == State::Capturing &&
        elapsed_since(now_ms, started_at_ms_, cfg_.max_session_ms)) {
        begin_stopping_capture(now_ms);
        return;
    }

    // Only discard buffered audio after stop if Bridge stays unreachable for 10 s.
    if (state_ == State::Draining &&
        !bridge_ready_ &&
        elapsed_since(now_ms, stopped_at_ms_, cfg_.post_stop_timeout_ms)) {
        ring.discard();
        enter_error(kNoContactMessage, now_ms);
        return;
    }

    if ((state_ == State::ShowingResult ||
         state_ == State::ShowingEmpty ||
         state_ == State::ShowingCancelled ||
         state_ == State::ShowingError) &&
        static_cast<int32_t>(now_ms - banner_until_ms_) >= 0) {
        state_ = State::Idle;
        suppress_next_btn_b_click_ = false;
        display_text_.clear();
    }
}

OutboundAction SessionController::next_outbound(uint32_t now_ms, PcmRingBuffer& ring) {
    tick(now_ms, ring);

    if (!bridge_ready_) {
        return {};
    }

    if (pending_cancel_session_id_.has_value()) {
        const uint64_t cancel_id = *pending_cancel_session_id_;
        pending_cancel_session_id_.reset();
        OutboundAction action{};
        action.kind = OutboundKind::Text;
        action.text = encode_cancel(cancel_id);
        return action;
    }

    if (state_ != State::Capturing &&
        state_ != State::StoppingCapture &&
        state_ != State::Draining) {
        if (pending_enter_) {
            pending_enter_ = false;
            OutboundAction action{};
            action.kind = OutboundKind::Text;
            action.text = encode_enter();
            return action;
        }
        return {};
    }

    if (!start_sent_) {
        start_sent_ = true;
        OutboundAction action{};
        action.kind = OutboundKind::Text;
        action.is_start = true;
        action.text = encode_start(session_id_, cfg_.sample_rate_hz, session_battery_pct_);
        return action;
    }

    if (ring.available() >= cfg_.ws_frame_bytes) {
        OutboundAction action{};
        action.kind = OutboundKind::Binary;
        action.binary.resize(cfg_.ws_frame_bytes);
        const size_t n = ring.read_exact(action.binary.data(), cfg_.ws_frame_bytes);
        if (n == cfg_.ws_frame_bytes) {
            return action;
        }
    }

    if (state_ == State::Draining) {
        if (ring.available() > 0) {
            OutboundAction action{};
            action.kind = OutboundKind::Binary;
            action.binary.resize(cfg_.ws_frame_bytes);
            const size_t n = ring.read_up_to(action.binary.data(), cfg_.ws_frame_bytes);
            action.binary.resize(n);
            if (n > 0) {
                return action;
            }
        }
        if (!stop_sent_) {
            stop_sent_ = true;
            state_ = State::AwaitingResult;
            OutboundAction action{};
            action.kind = OutboundKind::Text;
            action.text = encode_stop(session_id_);
            return action;
        }
    }

    return {};
}

UiSnapshot SessionController::ui_snapshot(uint32_t now_ms) const {
    UiSnapshot snap{};
    snap.bridge_ready = bridge_ready_;
    snap.muted = muted_;
    switch (state_) {
        case State::Idle:
            snap.phase = bridge_ready_ ? UiPhase::Ready : UiPhase::Connecting;
            break;
        case State::Capturing:
            snap.phase = UiPhase::OnAir;
            snap.buffering = !bridge_ready_;
            snap.elapsed_ms = static_cast<uint32_t>(now_ms - started_at_ms_);
            break;
        case State::StoppingCapture:
        case State::Draining:
        case State::AwaitingResult:
            snap.phase = UiPhase::Transcribing;
            snap.buffering = !bridge_ready_;
            snap.elapsed_ms = static_cast<uint32_t>(stopped_at_ms_ - started_at_ms_);
            break;
        case State::ShowingResult:
            snap.phase = UiPhase::Result;
            snap.text = display_text_;
            snap.latency_ms = last_latency_ms_;
            break;
        case State::ShowingEmpty:
            snap.phase = UiPhase::Empty;
            snap.text = display_text_;
            break;
        case State::ShowingCancelled:
            snap.phase = UiPhase::Cancelled;
            snap.text = display_text_;
            break;
        case State::ShowingError:
            snap.phase = UiPhase::Error;
            snap.text = display_text_;
            break;
    }
    return snap;
}

ChirpKind SessionController::take_pending_chirp() {
    const ChirpKind chirp = pending_chirp_;
    pending_chirp_ = ChirpKind::None;
    return chirp;
}

void SessionController::queue_chirp(ChirpKind kind) {
    if (!muted_) {
        pending_chirp_ = kind;
    }
}

void SessionController::begin_stopping_capture(uint32_t now_ms) {
    state_ = State::StoppingCapture;
    stopped_at_ms_ = now_ms;
    ignore_button_until_release_ = true;
    queue_chirp(ChirpKind::Error);
}

void SessionController::begin_draining(uint32_t now_ms) {
    state_ = State::Draining;
    stopped_at_ms_ = now_ms;
}

void SessionController::enter_error(const std::string& message, uint32_t now_ms) {
    display_text_ = message;
    last_latency_ms_ = 0;
    banner_until_ms_ = now_ms + cfg_.notice_display_ms;
    state_ = State::ShowingError;
    queue_chirp(ChirpKind::Error);
}

} // namespace ptt
