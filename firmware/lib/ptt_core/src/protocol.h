#pragma once

#include <cstdint>
#include <optional>
#include <string>

namespace ptt {

enum class BridgeEventType {
    Hello,
    Result,
    Empty,
    Error,
};

enum class EmptyReason {
    Silence,
    TooShort,
    Blank,
    Unknown,
};

struct BridgeEvent {
    BridgeEventType type = BridgeEventType::Error;
    uint8_t protocol_version = 0;
    bool ready = false;
    std::string model;
    std::optional<uint64_t> bridge_id;
    std::optional<uint64_t> session_id;
    std::string text;
    uint64_t latency_ms = 0;
    EmptyReason empty_reason = EmptyReason::Unknown;
    std::string error_code;
    std::string error_message;
};

std::string encode_start(uint64_t session_id,
                         uint32_t sample_rate,
                         std::optional<uint8_t> battery_pct);

std::string encode_stop(uint64_t session_id, std::optional<uint64_t> boot_id = std::nullopt);

std::string encode_cancel(uint64_t session_id);

std::string encode_enter();

std::optional<BridgeEvent> parse_bridge_message(const std::string& json);

} // namespace ptt
