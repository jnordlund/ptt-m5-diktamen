#include <unity.h>

#include <cstdint>
#include <optional>
#include <string>
#include <vector>

#include "audio_metrics.h"
#include "ui_logic.h"

namespace {

void test_backlight_sleeps_after_15s_idle_and_wakes_for_5s_on_btn_b() {
    ptt::BacklightController bl(15000, 5000);

    // Starts awake at boot
    bl.reset_at_boot(0);
    TEST_ASSERT_TRUE(bl.is_awake());

    // Active before 15 s idle
    bl.tick(14999, /*is_idle=*/true);
    TEST_ASSERT_TRUE(bl.is_awake());

    // Turns off at 15 s idle (even on USB-C)
    bl.tick(15000, /*is_idle=*/true);
    TEST_ASSERT_FALSE(bl.is_awake());

    // BtnB press while asleep wakes for 5 s and reports it was asleep (so #14 won't send Enter)
    const bool was_awake = bl.on_user_wake(20000);
    TEST_ASSERT_FALSE(was_awake);
    TEST_ASSERT_TRUE(bl.is_awake());

    bl.tick(24999, /*is_idle=*/true);
    TEST_ASSERT_TRUE(bl.is_awake());

    bl.tick(25000, /*is_idle=*/true);
    TEST_ASSERT_FALSE(bl.is_awake());

    // Activity (e.g. ON AIR / Transcribing / Result) wakes immediately and stays awake while non-idle
    bl.on_activity(30000);
    TEST_ASSERT_TRUE(bl.is_awake());
    bl.tick(60000, /*is_idle=*/false);
    TEST_ASSERT_TRUE(bl.is_awake());

    // Once back to idle at 60000, counts 15 s from the last non-idle tick
    bl.tick(74999, /*is_idle=*/true);
    TEST_ASSERT_TRUE(bl.is_awake());
    bl.tick(75000, /*is_idle=*/true);
    TEST_ASSERT_FALSE(bl.is_awake());

    // Calling on_user_wake while already awake keeps it awake for full idle window and returns true
    bl.on_activity(80000);
    TEST_ASSERT_TRUE(bl.on_user_wake(81000));
    bl.tick(95999, /*is_idle=*/true);
    TEST_ASSERT_TRUE(bl.is_awake());
    bl.tick(96000, /*is_idle=*/true);
    TEST_ASSERT_FALSE(bl.is_awake());
}

void test_vu_level_maps_silence_speech_and_clipping_and_smooths_decay() {
    TEST_ASSERT_FLOAT_WITHIN(0.001f, 0.0f, ptt::compute_vu_level(nullptr, 0));

    std::vector<int16_t> silence(320, 0);
    TEST_ASSERT_FLOAT_WITHIN(0.001f, 0.0f,
                             ptt::compute_vu_level(silence.data(), silence.size()));

    // Quiet StickS3 MEMS room floor (measured 0.026..0.034 RMS, amplitude ~1114) stays at 0
    std::vector<int16_t> floor_noise(320, 1114);
    TEST_ASSERT_FLOAT_WITHIN(0.01f, 0.0f,
                             ptt::compute_vu_level(floor_noise.data(), floor_noise.size()));

    // Soft-to-normal StickS3 speech (~0.160 RMS, amplitude 5243) lands comfortably mid-bar
    std::vector<int16_t> speech(320, 5243);
    const float speech_vu = ptt::compute_vu_level(speech.data(), speech.size());
    TEST_ASSERT_TRUE(speech_vu > 0.40f && speech_vu < 0.70f);

    // Loud speech / clipping (~ 0 dBFS) saturates at 1.0
    std::vector<int16_t> loud(320, 32767);
    TEST_ASSERT_FLOAT_WITHIN(0.001f, 1.0f,
                             ptt::compute_vu_level(loud.data(), loud.size()));

    // VuMeter rises quickly on attack and decays smoothly on silence
    ptt::VuMeter meter;
    TEST_ASSERT_FLOAT_WITHIN(0.001f, 0.0f, meter.level());
    const float after_attack = meter.update(0.8f);
    TEST_ASSERT_TRUE(after_attack >= 0.6f);
    const float after_decay_1 = meter.update(0.0f);
    TEST_ASSERT_TRUE(after_decay_1 > 0.1f && after_decay_1 < after_attack);
    const float after_decay_2 = meter.update(0.0f);
    TEST_ASSERT_TRUE(after_decay_2 < after_decay_1);

    meter.reset();
    TEST_ASSERT_FLOAT_WITHIN(0.001f, 0.0f, meter.level());
}

void test_wrap_utf8_preview_wraps_swedish_words_and_ellipsizes_cleanly() {
    // 1. Short Swedish text with 2-byte UTF-8 chars counts codepoints (not bytes)
    const auto single = ptt::wrap_utf8_preview("ÅÄÖ åäö är klart!", 17, 5);
    TEST_ASSERT_EQUAL_UINT32(1, single.size());
    TEST_ASSERT_EQUAL_STRING("ÅÄÖ åäö är klart!", single[0].c_str());

    // 2. Multi-word Swedish sentence wraps cleanly at word boundaries
    const auto wrapped = ptt::wrap_utf8_preview(
        "Hej på dig, här är en svensk mening med åäö.", 16, 6);
    TEST_ASSERT_EQUAL_UINT32(3, wrapped.size());
    TEST_ASSERT_EQUAL_STRING("Hej på dig, här", wrapped[0].c_str());
    TEST_ASSERT_EQUAL_STRING("är en svensk", wrapped[1].c_str());
    TEST_ASSERT_EQUAL_STRING("mening med åäö.", wrapped[2].c_str());

    // 3. Long transcript exceeding max_lines truncates with "..." without splitting UTF-8
    const auto truncated = ptt::wrap_utf8_preview(
        "Första raden med åäö och andra raden med öäå och tredje raden som fortsätter länge.",
        14, 3);
    TEST_ASSERT_EQUAL_UINT32(3, truncated.size());
    const std::string& last = truncated.back();
    TEST_ASSERT_TRUE(last.size() >= 3);
    TEST_ASSERT_EQUAL_STRING("...", last.substr(last.size() - 3).c_str());
    TEST_ASSERT_LESS_OR_EQUAL_UINT32(14, ptt::utf8_codepoint_count(last));

    // 4. Overlong single Swedish compound word splits cleanly at UTF-8 codepoint boundary
    const auto long_word = ptt::wrap_utf8_preview("Ånglokomotivsförare", 8, 3);
    TEST_ASSERT_EQUAL_UINT32(3, long_word.size());
    TEST_ASSERT_EQUAL_STRING("Ånglokom", long_word[0].c_str());
    TEST_ASSERT_EQUAL_STRING("otivsför", long_word[1].c_str());
    TEST_ASSERT_EQUAL_STRING("are", long_word[2].c_str());
}

void test_battery_filter_holds_steady_while_charging_with_noisy_readings() {
    ptt::BatteryLevelFilter filter(0.2f);
    TEST_ASSERT_EQUAL_UINT8(60, *filter.update(60, /*charging=*/true));

    // USB-C charge current makes raw readings bounce +-8 %: display must never drop
    const uint8_t noisy[] = {52, 68, 55, 66, 53, 67, 58, 62, 54, 65};
    uint8_t last = 60;
    for (uint8_t raw : noisy) {
        const uint8_t shown = *filter.update(raw, /*charging=*/true);
        TEST_ASSERT_TRUE(shown >= last);
        TEST_ASSERT_TRUE(shown <= 62);
        last = shown;
    }

    // Unreadable sample keeps last shown value
    TEST_ASSERT_EQUAL_UINT8(last, *filter.update(std::nullopt, true));
}

void test_battery_filter_only_decreases_while_discharging() {
    ptt::BatteryLevelFilter filter(0.2f);
    TEST_ASSERT_FALSE(filter.update(std::nullopt, false).has_value());
    TEST_ASSERT_EQUAL_UINT8(80, *filter.update(80, false));
    TEST_ASSERT_EQUAL_UINT8(80, *filter.update(90, false));
    for (int i = 0; i < 30; ++i) {
        filter.update(50, false);
    }
    TEST_ASSERT_EQUAL_UINT8(50, *filter.displayed());
}

} // namespace

int main() {
    UNITY_BEGIN();
    RUN_TEST(test_backlight_sleeps_after_15s_idle_and_wakes_for_5s_on_btn_b);
    RUN_TEST(test_vu_level_maps_silence_speech_and_clipping_and_smooths_decay);
    RUN_TEST(test_wrap_utf8_preview_wraps_swedish_words_and_ellipsizes_cleanly);
    RUN_TEST(test_battery_filter_holds_steady_while_charging_with_noisy_readings);
    RUN_TEST(test_battery_filter_only_decreases_while_discharging);
    return UNITY_END();
}
