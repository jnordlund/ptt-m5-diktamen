#include <unity.h>

#include <optional>
#include <string>

#include "protocol.h"

namespace {

void test_encodes_start_and_stop_matching_bridge_schema() {
    const std::string start_with_battery = ptt::encode_start(42, 16000, 84);
    TEST_ASSERT_EQUAL_STRING(
        "{\"type\":\"start\",\"session_id\":42,\"sample_rate\":16000,\"battery_pct\":84}",
        start_with_battery.c_str());

    const std::string start_without_battery = ptt::encode_start(7, 16000, std::nullopt);
    TEST_ASSERT_EQUAL_STRING(
        "{\"type\":\"start\",\"session_id\":7,\"sample_rate\":16000}",
        start_without_battery.c_str());

    const std::string stop_json = ptt::encode_stop(42);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"stop\",\"session_id\":42}", stop_json.c_str());

    const std::string cancel_json = ptt::encode_cancel(42);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"cancel\",\"session_id\":42}", cancel_json.c_str());

    const std::string enter_json = ptt::encode_enter();
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"enter\"}", enter_json.c_str());
}

void test_parses_bridge_hello_message() {
    const char* raw =
        "{\"type\":\"hello\",\"v\":1,\"model\":\"pianissimo-sv-Q8_0\",\"ready\":true}";
    const std::optional<ptt::BridgeEvent> parsed = ptt::parse_bridge_message(raw);
    TEST_ASSERT_TRUE(parsed.has_value());
    TEST_ASSERT_EQUAL(ptt::BridgeEventType::Hello, parsed->type);
    TEST_ASSERT_EQUAL_UINT8(1, parsed->protocol_version);
    TEST_ASSERT_EQUAL_STRING("pianissimo-sv-Q8_0", parsed->model.c_str());
    TEST_ASSERT_TRUE(parsed->ready);
}

void test_parses_result_with_swedish_utf8_and_json_escapes() {
    const char* raw =
        "{\"type\":\"result\",\"session_id\":42,"
        "\"text\":\"Hej, \\\"\\u00e5\\u00e4\\u00f6\\\" och ÅÄÖ!\\nRad 2\","
        "\"latency_ms\":85}";
    const std::optional<ptt::BridgeEvent> parsed = ptt::parse_bridge_message(raw);
    TEST_ASSERT_TRUE(parsed.has_value());
    TEST_ASSERT_EQUAL(ptt::BridgeEventType::Result, parsed->type);
    TEST_ASSERT_TRUE(parsed->session_id.has_value());
    TEST_ASSERT_EQUAL_UINT64(42, *parsed->session_id);
    TEST_ASSERT_EQUAL_UINT64(85, parsed->latency_ms);
    TEST_ASSERT_EQUAL_STRING("Hej, \"åäö\" och ÅÄÖ!\nRad 2", parsed->text.c_str());
}

void test_parses_empty_reasons_and_errors_with_optional_session_id() {
    const auto silence = ptt::parse_bridge_message(
        "{\"type\":\"empty\",\"session_id\":9,\"reason\":\"silence\"}");
    TEST_ASSERT_TRUE(silence.has_value());
    TEST_ASSERT_EQUAL(ptt::BridgeEventType::Empty, silence->type);
    TEST_ASSERT_EQUAL_UINT64(9, *silence->session_id);
    TEST_ASSERT_EQUAL(ptt::EmptyReason::Silence, silence->empty_reason);

    const auto too_short = ptt::parse_bridge_message(
        "{\"type\":\"empty\",\"session_id\":10,\"reason\":\"too_short\"}");
    TEST_ASSERT_TRUE(too_short.has_value());
    TEST_ASSERT_EQUAL(ptt::EmptyReason::TooShort, too_short->empty_reason);

    const auto conn_err = ptt::parse_bridge_message(
        "{\"type\":\"error\",\"code\":\"invalid_message\",\"message\":\"bad frame\"}");
    TEST_ASSERT_TRUE(conn_err.has_value());
    TEST_ASSERT_EQUAL(ptt::BridgeEventType::Error, conn_err->type);
    TEST_ASSERT_FALSE(conn_err->session_id.has_value());
    TEST_ASSERT_EQUAL_STRING("invalid_message", conn_err->error_code.c_str());
    TEST_ASSERT_EQUAL_STRING("bad frame", conn_err->error_message.c_str());

    const auto session_err = ptt::parse_bridge_message(
        "{\"type\":\"error\",\"session_id\":11,\"code\":\"paste_failed\",\"message\":\"no accessibility\"}");
    TEST_ASSERT_TRUE(session_err.has_value());
    TEST_ASSERT_TRUE(session_err->session_id.has_value());
    TEST_ASSERT_EQUAL_UINT64(11, *session_err->session_id);
    TEST_ASSERT_EQUAL_STRING("paste_failed", session_err->error_code.c_str());
}

void test_rejects_malformed_or_unknown_messages() {
    TEST_ASSERT_FALSE(ptt::parse_bridge_message("").has_value());
    TEST_ASSERT_FALSE(ptt::parse_bridge_message("not json").has_value());
    TEST_ASSERT_FALSE(ptt::parse_bridge_message("{\"type\":\"unknown\"}").has_value());
    TEST_ASSERT_FALSE(ptt::parse_bridge_message("{\"type\":\"result\",\"session_id\":1}").has_value());
    TEST_ASSERT_FALSE(ptt::parse_bridge_message("{\"type\":\"hello\",\"v\":1,\"ready\":true} trailing").has_value());
}

} // namespace

int main() {
    UNITY_BEGIN();
    RUN_TEST(test_encodes_start_and_stop_matching_bridge_schema);
    RUN_TEST(test_parses_bridge_hello_message);
    RUN_TEST(test_parses_result_with_swedish_utf8_and_json_escapes);
    RUN_TEST(test_parses_empty_reasons_and_errors_with_optional_session_id);
    RUN_TEST(test_rejects_malformed_or_unknown_messages);
    return UNITY_END();
}
