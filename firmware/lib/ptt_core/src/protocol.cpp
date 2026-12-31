#include "protocol.h"

#include <cctype>
#include <cstdlib>

namespace ptt {

namespace {

class JsonCursor {
public:
    explicit JsonCursor(const std::string& src) : src_(src) {}

    void skip_ws() {
        while (pos_ < src_.size() &&
               (src_[pos_] == ' ' || src_[pos_] == '\t' || src_[pos_] == '\r' ||
                src_[pos_] == '\n')) {
            ++pos_;
        }
    }

    bool consume(char expected) {
        skip_ws();
        if (pos_ >= src_.size() || src_[pos_] != expected) {
            return false;
        }
        ++pos_;
        return true;
    }

    bool at_end() {
        skip_ws();
        return pos_ >= src_.size();
    }

    char peek() {
        skip_ws();
        return (pos_ < src_.size()) ? src_[pos_] : '\0';
    }

    bool parse_string(std::string& out) {
        out.clear();
        if (!consume('"')) {
            return false;
        }
        while (pos_ < src_.size()) {
            const char c = src_[pos_++];
            if (c == '"') {
                return true;
            }
            if (c == '\\') {
                if (pos_ >= src_.size()) {
                    return false;
                }
                const char esc = src_[pos_++];
                switch (esc) {
                    case '"': out.push_back('"'); break;
                    case '\\': out.push_back('\\'); break;
                    case '/': out.push_back('/'); break;
                    case 'b': out.push_back('\b'); break;
                    case 'f': out.push_back('\f'); break;
                    case 'n': out.push_back('\n'); break;
                    case 'r': out.push_back('\r'); break;
                    case 't': out.push_back('\t'); break;
                    case 'u': {
                        uint32_t cp = 0;
                        if (!parse_hex4(cp)) {
                            return false;
                        }
                        append_utf8(out, cp);
                        break;
                    }
                    default:
                        return false;
                }
            } else {
                out.push_back(c);
            }
        }
        return false;
    }

    bool parse_uint64(uint64_t& out) {
        skip_ws();
        if (pos_ >= src_.size() || !std::isdigit(static_cast<unsigned char>(src_[pos_]))) {
            return false;
        }
        uint64_t value = 0;
        while (pos_ < src_.size() && std::isdigit(static_cast<unsigned char>(src_[pos_]))) {
            const uint64_t digit = static_cast<uint64_t>(src_[pos_] - '0');
            if (value > (UINT64_MAX - digit) / 10) {
                return false;
            }
            value = value * 10 + digit;
            ++pos_;
        }
        out = value;
        return true;
    }

    bool parse_bool(bool& out) {
        skip_ws();
        if (src_.compare(pos_, 4, "true") == 0) {
            pos_ += 4;
            out = true;
            return true;
        }
        if (src_.compare(pos_, 5, "false") == 0) {
            pos_ += 5;
            out = false;
            return true;
        }
        return false;
    }

    bool skip_value() {
        const char c = peek();
        if (c == '"') {
            std::string dummy;
            return parse_string(dummy);
        }
        if (c == '{' || c == '[') {
            const char open = c;
            const char close = (c == '{') ? '}' : ']';
            ++pos_;
            int depth = 1;
            while (pos_ < src_.size() && depth > 0) {
                if (src_[pos_] == '"') {
                    std::string dummy;
                    if (!parse_string(dummy)) {
                        return false;
                    }
                    continue;
                }
                if (src_[pos_] == open) {
                    ++depth;
                } else if (src_[pos_] == close) {
                    --depth;
                }
                ++pos_;
            }
            return depth == 0;
        }
        if (c == 't' || c == 'f') {
            bool dummy = false;
            return parse_bool(dummy);
        }
        if (c == 'n' && src_.compare(pos_, 4, "null") == 0) {
            pos_ += 4;
            return true;
        }
        if (c == '-' || std::isdigit(static_cast<unsigned char>(c))) {
            if (src_[pos_] == '-') {
                ++pos_;
            }
            bool any_digit = false;
            while (pos_ < src_.size() &&
                   (std::isdigit(static_cast<unsigned char>(src_[pos_])) ||
                    src_[pos_] == '.' || src_[pos_] == 'e' || src_[pos_] == 'E' ||
                    src_[pos_] == '+' || src_[pos_] == '-')) {
                if (std::isdigit(static_cast<unsigned char>(src_[pos_]))) {
                    any_digit = true;
                }
                ++pos_;
            }
            return any_digit;
        }
        return false;
    }

private:
    bool parse_hex4(uint32_t& out) {
        if (pos_ + 4 > src_.size()) {
            return false;
        }
        uint32_t value = 0;
        for (int i = 0; i < 4; ++i) {
            const char c = src_[pos_++];
            value <<= 4;
            if (c >= '0' && c <= '9') {
                value |= static_cast<uint32_t>(c - '0');
            } else if (c >= 'a' && c <= 'f') {
                value |= static_cast<uint32_t>(10 + (c - 'a'));
            } else if (c >= 'A' && c <= 'F') {
                value |= static_cast<uint32_t>(10 + (c - 'A'));
            } else {
                return false;
            }
        }
        out = value;
        return true;
    }

    static void append_utf8(std::string& out, uint32_t cp) {
        if (cp <= 0x7F) {
            out.push_back(static_cast<char>(cp));
        } else if (cp <= 0x7FF) {
            out.push_back(static_cast<char>(0xC0 | ((cp >> 6) & 0x1F)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        } else {
            out.push_back(static_cast<char>(0xE0 | ((cp >> 12) & 0x0F)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        }
    }

    const std::string& src_;
    size_t pos_ = 0;
};

} // namespace

std::string encode_start(uint64_t session_id,
                         uint32_t sample_rate,
                         std::optional<uint8_t> battery_pct) {
    std::string json = "{\"type\":\"start\",\"session_id\":" +
                       std::to_string(session_id) +
                       ",\"sample_rate\":" + std::to_string(sample_rate);
    if (battery_pct.has_value()) {
        json += ",\"battery_pct\":" + std::to_string(*battery_pct);
    }
    json.push_back('}');
    return json;
}

std::string encode_stop(uint64_t session_id, std::optional<uint64_t> boot_id) {
    std::string json = "{\"type\":\"stop\",\"session_id\":" + std::to_string(session_id);
    if (boot_id) {
        json += ",\"boot_id\":" + std::to_string(*boot_id);
    }
    return json + "}";
}

std::string encode_cancel(uint64_t session_id) {
    return "{\"type\":\"cancel\",\"session_id\":" + std::to_string(session_id) + "}";
}

std::string encode_enter() {
    return "{\"type\":\"enter\"}";
}

std::optional<BridgeEvent> parse_bridge_message(const std::string& json) {
    JsonCursor cursor(json);
    if (!cursor.consume('{')) {
        return std::nullopt;
    }

    std::string type;
    uint64_t version = 0;
    bool has_version = false;
    bool ready = false;
    bool has_ready = false;
    std::string model;
    std::optional<uint64_t> bridge_id;
    std::optional<uint64_t> session_id;
    std::string text;
    bool has_text = false;
    uint64_t latency_ms = 0;
    std::string reason;
    std::string code;
    std::string message;

    bool first = true;
    while (true) {
        if (cursor.peek() == '}') {
            cursor.consume('}');
            break;
        }
        if (!first && !cursor.consume(',')) {
            return std::nullopt;
        }
        first = false;

        std::string key;
        if (!cursor.parse_string(key) || !cursor.consume(':')) {
            return std::nullopt;
        }

        if (key == "type") {
            if (!cursor.parse_string(type)) return std::nullopt;
        } else if (key == "v") {
            if (!cursor.parse_uint64(version)) return std::nullopt;
            has_version = true;
        } else if (key == "ready") {
            if (!cursor.parse_bool(ready)) return std::nullopt;
            has_ready = true;
        } else if (key == "model") {
            if (!cursor.parse_string(model)) return std::nullopt;
        } else if (key == "bridge_id") {
            uint64_t id = 0;
            if (!cursor.parse_uint64(id)) return std::nullopt;
            bridge_id = id;
        } else if (key == "session_id") {
            uint64_t sid = 0;
            if (!cursor.parse_uint64(sid)) return std::nullopt;
            session_id = sid;
        } else if (key == "text") {
            if (!cursor.parse_string(text)) return std::nullopt;
            has_text = true;
        } else if (key == "latency_ms") {
            if (!cursor.parse_uint64(latency_ms)) return std::nullopt;
        } else if (key == "reason") {
            if (!cursor.parse_string(reason)) return std::nullopt;
        } else if (key == "code") {
            if (!cursor.parse_string(code)) return std::nullopt;
        } else if (key == "message") {
            if (!cursor.parse_string(message)) return std::nullopt;
        } else {
            if (!cursor.skip_value()) return std::nullopt;
        }
    }

    if (!cursor.at_end()) {
        return std::nullopt;
    }

    BridgeEvent event{};
    if (type == "hello") {
        if (!has_version || !has_ready) {
            return std::nullopt;
        }
        event.type = BridgeEventType::Hello;
        event.protocol_version = static_cast<uint8_t>(version);
        event.model = std::move(model);
        event.ready = ready;
        event.bridge_id = bridge_id;
        return event;
    }

    if (type == "result") {
        if (!session_id.has_value() || !has_text) {
            return std::nullopt;
        }
        event.type = BridgeEventType::Result;
        event.session_id = session_id;
        event.text = std::move(text);
        event.latency_ms = latency_ms;
        return event;
    }

    if (type == "empty") {
        if (!session_id.has_value()) {
            return std::nullopt;
        }
        event.type = BridgeEventType::Empty;
        event.session_id = session_id;
        if (reason == "silence") {
            event.empty_reason = EmptyReason::Silence;
        } else if (reason == "too_short") {
            event.empty_reason = EmptyReason::TooShort;
        } else if (reason == "blank") {
            event.empty_reason = EmptyReason::Blank;
        } else {
            event.empty_reason = EmptyReason::Unknown;
        }
        return event;
    }

    if (type == "error") {
        event.type = BridgeEventType::Error;
        event.session_id = session_id;
        event.error_code = std::move(code);
        event.error_message = std::move(message);
        return event;
    }

    return std::nullopt;
}

} // namespace ptt
