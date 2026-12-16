#include <unity.h>

#include <cstdint>
#include <optional>
#include <string>
#include <vector>

#include "audio_metrics.h"
#include "ui_logic.h"

namespace {

void test_backlight_dims_after_5s_and_turns_off_after_30s_idle() {
    using ptt::BacklightLevel;
    ptt::BacklightController bl(5000, 30000);

    // Starts at full brightness at boot
    bl.reset_at_boot(0);
    TEST_ASSERT_EQUAL(BacklightLevel::Full, bl.level());

    // Full until 5 s idle, then dimmed (still awake) until 30 s, then off (even on USB-C)
    bl.tick(4999, /*is_idle=*/true);
    TEST_ASSERT_EQUAL(BacklightLevel::Full, bl.level());
    bl.tick(5000, /*is_idle=*/true);
    TEST_ASSERT_EQUAL(BacklightLevel::Dim, bl.level());
    TEST_ASSERT_TRUE(bl.is_awake());
    bl.tick(29999, /*is_idle=*/true);
    TEST_ASSERT_EQUAL(BacklightLevel::Dim, bl.level());
    bl.tick(30000, /*is_idle=*/true);
    TEST_ASSERT_EQUAL(BacklightLevel::Off, bl.level());
    TEST_ASSERT_FALSE(bl.is_awake());

    // Activity (e.g. ON AIR / Transcribing / Result) restores full brightness and holds it
    // while non-idle; the schedule restarts from the last non-idle tick
    bl.on_activity(40000);
    TEST_ASSERT_EQUAL(BacklightLevel::Full, bl.level());
    bl.tick(60000, /*is_idle=*/false);
    TEST_ASSERT_EQUAL(BacklightLevel::Full, bl.level());
    bl.tick(64999, /*is_idle=*/true);
    TEST_ASSERT_EQUAL(BacklightLevel::Full, bl.level());
    bl.tick(65000, /*is_idle=*/true);
    TEST_ASSERT_EQUAL(BacklightLevel::Dim, bl.level());
    bl.tick(90000, /*is_idle=*/true);
    TEST_ASSERT_EQUAL(BacklightLevel::Off, bl.level());
}

void test_backlight_btn_b_wake_follows_the_same_schedule() {
    using ptt::BacklightLevel;
    ptt::BacklightController bl(5000, 30000);
    bl.reset_at_boot(0);
    bl.tick(30000, /*is_idle=*/true);
    TEST_ASSERT_FALSE(bl.is_awake());

    // BtnB while off wakes at full brightness and reports it was off (so it won't send Enter)
    TEST_ASSERT_FALSE(bl.on_user_wake(40000));
    TEST_ASSERT_EQUAL(BacklightLevel::Full, bl.level());
    bl.tick(45000, /*is_idle=*/true);
    TEST_ASSERT_EQUAL(BacklightLevel::Dim, bl.level());

    // BtnB while dimmed counts as already on and restores full brightness
    TEST_ASSERT_TRUE(bl.on_user_wake(50000));
    TEST_ASSERT_EQUAL(BacklightLevel::Full, bl.level());
    bl.tick(54999, /*is_idle=*/true);
    TEST_ASSERT_EQUAL(BacklightLevel::Full, bl.level());
    bl.tick(79999, /*is_idle=*/true);
    TEST_ASSERT_EQUAL(BacklightLevel::Dim, bl.level());
    bl.tick(80000, /*is_idle=*/true);
    TEST_ASSERT_EQUAL(BacklightLevel::Off, bl.level());
}

void test_backlight_stays_off_across_millis_wrap() {
    ptt::BacklightController bl(5000, 30000);
    bl.reset_at_boot(0xFFFFF000U);
    bl.tick(0xFFFFF000U + 30000U, /*is_idle=*/true); // wraps past 0
    TEST_ASSERT_FALSE(bl.is_awake());
    bl.tick(0xFFFFF000U, /*is_idle=*/true); // ~49 days later the raw difference is small again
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

void test_battery_filter_follows_boot_sag_then_only_decreases_on_battery() {
    ptt::BatteryLevelFilter filter(20000, 1.0f);
    TEST_ASSERT_FALSE(filter.update(std::nullopt, /*usb_power=*/false, 0).has_value());
    // A level is shown right away, even if the boot reading is still high
    TEST_ASSERT_EQUAL_UINT8(93, *filter.update(93, false, 0));
    // While the boot sag settles it follows the reading both ways
    TEST_ASSERT_EQUAL_UINT8(88, *filter.update(88, false, 5000));
    TEST_ASSERT_EQUAL_UINT8(89, *filter.update(89, false, 19999));
    // Settled: on battery it no longer moves up
    TEST_ASSERT_EQUAL_UINT8(89, *filter.update(91, false, 20000));
    TEST_ASSERT_EQUAL_UINT8(87, *filter.update(87, false, 21000));
    // Unreadable sample keeps the last shown value
    TEST_ASSERT_EQUAL_UINT8(87, *filter.update(std::nullopt, false, 22000));
}

void test_battery_filter_only_decreases_on_battery() {
    ptt::BatteryLevelFilter filter(0);
    TEST_ASSERT_FALSE(filter.update(std::nullopt, false, 0).has_value());
    TEST_ASSERT_EQUAL_UINT8(80, *filter.update(80, false, 0));
    TEST_ASSERT_EQUAL_UINT8(80, *filter.update(90, false, 1000));
    for (uint32_t i = 0; i < 30; ++i) {
        filter.update(50, false, 2000 + i * 1000);
    }
    TEST_ASSERT_EQUAL_UINT8(50, *filter.displayed());
}

void test_battery_filter_holds_steady_on_usb_with_noisy_readings() {
    ptt::BatteryLevelFilter filter(0);
    TEST_ASSERT_EQUAL_UINT8(85, *filter.update(85, /*usb_power=*/true, 0));
    // CHG_STAT flicker / charge current make raw readings bounce +-2 %: no flicker shown
    const uint8_t noisy[] = {83, 87, 84, 86, 83, 87, 85, 84, 86, 85};
    uint32_t t = 1000;
    for (uint8_t raw : noisy) {
        TEST_ASSERT_EQUAL_UINT8(85, *filter.update(raw, true, t));
        t += 1000;
    }
}

void test_battery_filter_follows_level_both_ways_on_usb() {
    ptt::BatteryLevelFilter filter(0);
    TEST_ASSERT_EQUAL_UINT8(66, *filter.update(66, true, 0));
    // Charging while running: the level climbs instead of sticking at the boot value
    uint32_t t = 1000;
    for (int i = 0; i < 30; ++i, t += 1000) {
        filter.update(75, true, t);
    }
    TEST_ASSERT_UINT8_WITHIN(1, 75, *filter.displayed());
    // Charger idle while the Handset runs off the cell: the level drops on USB too
    for (int i = 0; i < 30; ++i, t += 1000) {
        filter.update(70, true, t);
    }
    TEST_ASSERT_UINT8_WITHIN(1, 70, *filter.displayed());
}

} // namespace

int main() {
    UNITY_BEGIN();
    RUN_TEST(test_backlight_dims_after_5s_and_turns_off_after_30s_idle);
    RUN_TEST(test_backlight_btn_b_wake_follows_the_same_schedule);
    RUN_TEST(test_backlight_stays_off_across_millis_wrap);
    RUN_TEST(test_vu_level_maps_silence_speech_and_clipping_and_smooths_decay);
    RUN_TEST(test_wrap_utf8_preview_wraps_swedish_words_and_ellipsizes_cleanly);
    RUN_TEST(test_battery_filter_follows_boot_sag_then_only_decreases_on_battery);
    RUN_TEST(test_battery_filter_only_decreases_on_battery);
    RUN_TEST(test_battery_filter_holds_steady_on_usb_with_noisy_readings);
    RUN_TEST(test_battery_filter_follows_level_both_ways_on_usb);
    return UNITY_END();
}
