#include <unity.h>

#include <cstdint>
#include <vector>

#include "audio_metrics.h"
#include "power_policy.h"

namespace {

void test_wifi_power_policy_enters_min_modem_sleep_after_idle_grace_and_wakes_immediately() {
    ptt::WifiPowerPolicy policy(/*idle_grace_ms=*/2000);

    // Boot / connecting stays Active (WIFI_PS_NONE)
    TEST_ASSERT_EQUAL(ptt::WifiPowerMode::Active,
                      policy.evaluate(/*wifi_connected=*/false, /*idle_ready=*/false, 0));
    TEST_ASSERT_EQUAL(ptt::WifiPowerMode::Active,
                      policy.evaluate(/*wifi_connected=*/true, /*idle_ready=*/false, 500));

    // Connected & idle_ready starts 2 s grace timer before enabling Modem Sleep
    TEST_ASSERT_EQUAL(ptt::WifiPowerMode::Active,
                      policy.evaluate(true, true, 1000));
    TEST_ASSERT_EQUAL(ptt::WifiPowerMode::Active,
                      policy.evaluate(true, true, 2999));

    // At >= 2 s stable idle -> MinModemSleep (WIFI_PS_MIN_MODEM)
    TEST_ASSERT_EQUAL(ptt::WifiPowerMode::MinModemSleep,
                      policy.evaluate(true, true, 3000));
    TEST_ASSERT_EQUAL(ptt::WifiPowerMode::MinModemSleep,
                      policy.evaluate(true, true, 20000));

    // Any Dictation Session or non-idle activity immediately wakes to Active
    TEST_ASSERT_EQUAL(ptt::WifiPowerMode::Active,
                      policy.evaluate(true, false, 20010));

    // Returning to idle waits another full 2 s grace window before sleeping again
    TEST_ASSERT_EQUAL(ptt::WifiPowerMode::Active,
                      policy.evaluate(true, true, 25000));
    TEST_ASSERT_EQUAL(ptt::WifiPowerMode::Active,
                      policy.evaluate(true, true, 26999));
    TEST_ASSERT_EQUAL(ptt::WifiPowerMode::MinModemSleep,
                      policy.evaluate(true, true, 27000));

    // Wi-Fi drop wakes immediately to Active for fast reconnect
    TEST_ASSERT_EQUAL(ptt::WifiPowerMode::Active,
                      policy.evaluate(false, false, 28000));
}

void test_light_sleep_only_when_fully_idle_on_battery() {
    ptt::LightSleepInputs idle{};
    idle.screen_awake = false;
    idle.audio_active = false;
    idle.session_quiescent = true;
    idle.external_power = false;
    TEST_ASSERT_TRUE(ptt::allow_light_sleep(idle));

    auto screen_on = idle;
    screen_on.screen_awake = true;
    TEST_ASSERT_FALSE(ptt::allow_light_sleep(screen_on));

    auto audio = idle;
    audio.audio_active = true;
    TEST_ASSERT_FALSE(ptt::allow_light_sleep(audio));

    auto session = idle;
    session.session_quiescent = false;
    TEST_ASSERT_FALSE(ptt::allow_light_sleep(session));

    auto usb_power = idle; // computer or charger on USB-C
    usb_power.external_power = true;
    TEST_ASSERT_FALSE(ptt::allow_light_sleep(usb_power));

    // Default-constructed inputs are the safe, awake state
    TEST_ASSERT_FALSE(ptt::allow_light_sleep(ptt::LightSleepInputs{}));
}

void test_radio_sleep_policy_sleeps_after_idle_and_wakes_on_activity() {
    ptt::RadioSleepPolicy policy(/*sleep_after_idle_ms=*/60000);

    // Boot counts as activity at t=0
    TEST_ASSERT_FALSE(policy.should_sleep(/*quiescent=*/true, 59999));
    TEST_ASSERT_TRUE(policy.should_sleep(true, 60000));

    // Never sleeps while a session, result, or queued message is in flight
    TEST_ASSERT_FALSE(policy.should_sleep(/*quiescent=*/false, 120000));

    // A button press restarts the idle window
    policy.on_activity(100000);
    TEST_ASSERT_FALSE(policy.should_sleep(true, 159999));
    TEST_ASSERT_TRUE(policy.should_sleep(true, 160000));
}

void test_radio_sleep_policy_handles_millis_wraparound() {
    ptt::RadioSleepPolicy policy(/*sleep_after_idle_ms=*/1000);
    policy.on_activity(0xFFFFFF00U);
    TEST_ASSERT_FALSE(policy.should_sleep(true, 0x00000100U)); // 512 ms later
    TEST_ASSERT_TRUE(policy.should_sleep(true, 0x000002E8U));  // 1000 ms later
}

void test_reconnect_backoff_doubles_to_cap_and_resets() {
    ptt::ReconnectBackoff backoff(/*initial_ms=*/2000, /*max_ms=*/30000);

    TEST_ASSERT_EQUAL_UINT32(2000, backoff.next_delay_ms());
    TEST_ASSERT_EQUAL_UINT32(4000, backoff.next_delay_ms());
    TEST_ASSERT_EQUAL_UINT32(8000, backoff.next_delay_ms());
    TEST_ASSERT_EQUAL_UINT32(16000, backoff.next_delay_ms());
    TEST_ASSERT_EQUAL_UINT32(30000, backoff.next_delay_ms());
    TEST_ASSERT_EQUAL_UINT32(30000, backoff.next_delay_ms());

    backoff.reset();
    TEST_ASSERT_EQUAL_UINT32(2000, backoff.next_delay_ms());
}

void test_reconnect_backoff_does_not_overflow_near_uint32_max() {
    ptt::ReconnectBackoff backoff(/*initial_ms=*/0x80000000U, /*max_ms=*/0xFFFFFFFFU);
    TEST_ASSERT_EQUAL_UINT32(0x80000000U, backoff.next_delay_ms());
    TEST_ASSERT_EQUAL_UINT32(0xFFFFFFFFU, backoff.next_delay_ms());
    TEST_ASSERT_EQUAL_UINT32(0xFFFFFFFFU, backoff.next_delay_ms());
}

void test_session_rms_tracker_matches_bridge_normalized_rms_across_chunks() {
    ptt::SessionRmsTracker tracker;
    TEST_ASSERT_FLOAT_WITHIN(0.00001f, 0.0f, tracker.rms());
    TEST_ASSERT_EQUAL_UINT32(0, tracker.sample_count());

    // Constant amplitude 3277 -> 3277 / 32768 = 0.100006
    std::vector<int16_t> chunk_a(320, 3277);
    tracker.add_samples(chunk_a.data(), chunk_a.size());
    TEST_ASSERT_EQUAL_UINT32(320, tracker.sample_count());
    TEST_ASSERT_FLOAT_WITHIN(0.0005f, 0.1000f, tracker.rms());

    // Adding an equal-length silent chunk halves mean-square -> rms = 0.1 / sqrt(2) ~= 0.07071
    std::vector<int16_t> chunk_b(320, 0);
    tracker.add_samples(chunk_b.data(), chunk_b.size());
    TEST_ASSERT_EQUAL_UINT32(640, tracker.sample_count());
    TEST_ASSERT_FLOAT_WITHIN(0.0005f, 0.07071f, tracker.rms());

    // Reset clears accumulator cleanly
    tracker.reset();
    TEST_ASSERT_EQUAL_UINT32(0, tracker.sample_count());
    TEST_ASSERT_FLOAT_WITHIN(0.00001f, 0.0f, tracker.rms());
}

} // namespace

int main() {
    UNITY_BEGIN();
    RUN_TEST(test_wifi_power_policy_enters_min_modem_sleep_after_idle_grace_and_wakes_immediately);
    RUN_TEST(test_light_sleep_only_when_fully_idle_on_battery);
    RUN_TEST(test_radio_sleep_policy_sleeps_after_idle_and_wakes_on_activity);
    RUN_TEST(test_radio_sleep_policy_handles_millis_wraparound);
    RUN_TEST(test_reconnect_backoff_doubles_to_cap_and_resets);
    RUN_TEST(test_reconnect_backoff_does_not_overflow_near_uint32_max);
    RUN_TEST(test_session_rms_tracker_matches_bridge_normalized_rms_across_chunks);
    return UNITY_END();
}
