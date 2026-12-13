#include <unity.h>

#include <cstdint>
#include <string>
#include <vector>

#include "chirp_policy.h"

namespace {

class RecordingCodec final : public ptt::HalfDuplexCodec {
public:
    bool mic_running = false;
    int mic_recording_polls_left = 0;
    bool speaker_running = false;
    int speaker_playing_polls_left = 0;
    bool overlap_detected = false;
    uint32_t total_delay_ms = 0;
    uint32_t delay_ms_before_speaker_end = 0;
    std::vector<std::string> events;

    bool is_mic_running() const override { return mic_running; }

    bool is_mic_recording() const override {
        return mic_recording_polls_left > 0;
    }

    bool mic_begin() override {
        if (speaker_running) {
            overlap_detected = true;
        }
        mic_running = true;
        events.push_back("mic_begin");
        return true;
    }

    void mic_end() override {
        mic_running = false;
        events.push_back("mic_end");
    }

    bool is_speaker_running() const override { return speaker_running; }

    bool is_speaker_playing() const override {
        return speaker_playing_polls_left > 0;
    }

    bool speaker_begin() override {
        if (mic_running) {
            overlap_detected = true;
        }
        speaker_running = true;
        events.push_back("speaker_begin");
        return true;
    }

    void speaker_set_volume(uint8_t volume) override {
        events.push_back("vol:" + std::to_string(volume));
    }

    void speaker_tone(uint16_t frequency_hz, uint16_t duration_ms) override {
        if (mic_running || !speaker_running) {
            overlap_detected = true;
        }
        // Mirror M5Unified: isPlaying() clears as soon as samples are copied into I2S DMA (~1 ms).
        speaker_playing_polls_left = 1;
        events.push_back("tone:" + std::to_string(frequency_hz) + ":" +
                         std::to_string(duration_ms));
    }

    void speaker_end() override {
        delay_ms_before_speaker_end = total_delay_ms;
        speaker_running = false;
        events.push_back("speaker_end");
    }

    void delay_ms(uint16_t ms) override {
        total_delay_ms += ms;
        if (mic_recording_polls_left > 0) {
            --mic_recording_polls_left;
        }
        if (speaker_playing_polls_left > 0) {
            --speaker_playing_polls_left;
        }
        if (ms > 1) {
            events.push_back("wait:" + std::to_string(ms));
        }
    }
};

void test_volume_is_hard_clamped_to_70_percent_battery_safe_cap() {
    TEST_ASSERT_EQUAL_UINT8(140, ptt::kDefaultChirpVolume);
    TEST_ASSERT_EQUAL_UINT8(178, ptt::kMaxBatterySafeChirpVolume);
    TEST_ASSERT_EQUAL_UINT8(0, ptt::clamp_chirp_volume(0));
    TEST_ASSERT_EQUAL_UINT8(140, ptt::clamp_chirp_volume(140));
    TEST_ASSERT_EQUAL_UINT8(178, ptt::clamp_chirp_volume(178));
    TEST_ASSERT_EQUAL_UINT8(178, ptt::clamp_chirp_volume(200));
    TEST_ASSERT_EQUAL_UINT8(178, ptt::clamp_chirp_volume(255));
}

void test_chirp_patterns_match_spec_frequencies_and_durations() {
    const auto start = ptt::chirp_pattern(ptt::ChirpKind::Start);
    TEST_ASSERT_EQUAL_UINT32(1, start.size());
    TEST_ASSERT_EQUAL_UINT16(880, start[0].frequency_hz);
    TEST_ASSERT_EQUAL_UINT16(35, start[0].duration_ms);

    const auto stop = ptt::chirp_pattern(ptt::ChirpKind::Stop);
    TEST_ASSERT_EQUAL_UINT32(1, stop.size());
    TEST_ASSERT_EQUAL_UINT16(660, stop[0].frequency_hz);
    TEST_ASSERT_EQUAL_UINT16(30, stop[0].duration_ms);

    const auto cancel = ptt::chirp_pattern(ptt::ChirpKind::Cancel);
    TEST_ASSERT_EQUAL_UINT32(2, cancel.size());
    TEST_ASSERT_EQUAL_UINT16(660, cancel[0].frequency_hz);
    TEST_ASSERT_EQUAL_UINT16(35, cancel[0].duration_ms);
    TEST_ASSERT_EQUAL_UINT16(440, cancel[1].frequency_hz);
    TEST_ASSERT_EQUAL_UINT16(45, cancel[1].duration_ms);

    const auto error = ptt::chirp_pattern(ptt::ChirpKind::Error);
    TEST_ASSERT_EQUAL_UINT32(3, error.size());
    TEST_ASSERT_EQUAL_UINT16(520, error[0].frequency_hz);
    TEST_ASSERT_GREATER_THAN_UINT16(0, error[0].duration_ms);
    TEST_ASSERT_EQUAL_UINT16(0, error[1].frequency_hz);
    TEST_ASSERT_GREATER_THAN_UINT16(0, error[1].duration_ms);
    TEST_ASSERT_EQUAL_UINT16(520, error[2].frequency_hz);
    TEST_ASSERT_GREATER_THAN_UINT16(0, error[2].duration_ms);

    TEST_ASSERT_TRUE(ptt::chirp_pattern(ptt::ChirpKind::None).empty());
}

void test_strict_half_duplex_start_and_stop_wait_for_acoustic_duration_and_never_overlap() {
    RecordingCodec codec;
    codec.speaker_running = true; // Simulate M5.begin() leaving Speaker active at boot
    ptt::HalfDuplexArbiter arbiter(codec, 240); // Over cap -> must clamp to 178

    arbiter.ensure_idle();
    TEST_ASSERT_FALSE(codec.speaker_running);
    TEST_ASSERT_FALSE(codec.mic_running);
    codec.events.clear();
    codec.total_delay_ms = 0;

    // Start-Chirp -> waits full 35 ms + DMA tail before Speaker.end() -> Mic.begin()
    TEST_ASSERT_TRUE(arbiter.play_start_chirp_and_enter_mic(false));
    TEST_ASSERT_FALSE(codec.overlap_detected);
    TEST_ASSERT_TRUE(codec.mic_running);
    TEST_ASSERT_FALSE(codec.speaker_running);
    TEST_ASSERT_GREATER_OR_EQUAL_UINT32(35, codec.delay_ms_before_speaker_end);
    TEST_ASSERT_LESS_THAN_UINT32(50, codec.delay_ms_before_speaker_end);
    TEST_ASSERT_EQUAL_STRING("speaker_begin", codec.events.front().c_str());
    TEST_ASSERT_EQUAL_STRING("speaker_end", codec.events[codec.events.size() - 2].c_str());
    TEST_ASSERT_EQUAL_STRING("mic_begin", codec.events.back().c_str());

    // Stop: drain recording -> Mic.end() -> Speaker.begin() -> Stop-Chirp (>=30 ms) -> Speaker.end()
    codec.events.clear();
    codec.total_delay_ms = 0;
    codec.mic_recording_polls_left = 2;
    arbiter.exit_mic_mode();
    arbiter.play_chirp(ptt::ChirpKind::Stop, false);
    TEST_ASSERT_FALSE(codec.overlap_detected);
    TEST_ASSERT_FALSE(codec.mic_running);
    TEST_ASSERT_FALSE(codec.speaker_running);
    TEST_ASSERT_EQUAL_INT(0, codec.mic_recording_polls_left);
    TEST_ASSERT_GREATER_OR_EQUAL_UINT32(30, codec.delay_ms_before_speaker_end);
    TEST_ASSERT_EQUAL_STRING("mic_end", codec.events.front().c_str());
    TEST_ASSERT_EQUAL_STRING("speaker_end", codec.events.back().c_str());
}

void test_cancel_and_error_chirps_wait_full_pattern_and_mute_suppresses_speaker() {
    RecordingCodec codec;
    ptt::HalfDuplexArbiter arbiter(codec); // Default 140

    // Cancel plays descending two-step Chirp (35 ms + 45 ms = 80 ms) and powers down Speaker
    codec.mic_running = true;
    arbiter.play_chirp(ptt::ChirpKind::Cancel, false);
    TEST_ASSERT_FALSE(codec.overlap_detected);
    TEST_ASSERT_FALSE(codec.mic_running);
    TEST_ASSERT_FALSE(codec.speaker_running);
    TEST_ASSERT_GREATER_OR_EQUAL_UINT32(80, codec.delay_ms_before_speaker_end);
    TEST_ASSERT_EQUAL_STRING("mic_end", codec.events[0].c_str());
    TEST_ASSERT_EQUAL_STRING("speaker_begin", codec.events[1].c_str());
    TEST_ASSERT_EQUAL_STRING("vol:140", codec.events[2].c_str());
    TEST_ASSERT_EQUAL_STRING("tone:660:35", codec.events[3].c_str());
    TEST_ASSERT_EQUAL_STRING("speaker_end", codec.events.back().c_str());

    // Error double Chirp (45 ms + 35 ms gap + 45 ms = 125 ms)
    codec.events.clear();
    codec.total_delay_ms = 0;
    arbiter.play_chirp(ptt::ChirpKind::Error, false);
    TEST_ASSERT_FALSE(codec.speaker_running);
    TEST_ASSERT_GREATER_OR_EQUAL_UINT32(125, codec.delay_ms_before_speaker_end);
    TEST_ASSERT_EQUAL_STRING("speaker_begin", codec.events[0].c_str());
    TEST_ASSERT_EQUAL_STRING("vol:140", codec.events[1].c_str());
    TEST_ASSERT_EQUAL_STRING("tone:520:45", codec.events[2].c_str());
    TEST_ASSERT_EQUAL_STRING("speaker_end", codec.events.back().c_str());

    // Muted mode never powers up Speaker
    codec.events.clear();
    TEST_ASSERT_TRUE(arbiter.play_start_chirp_and_enter_mic(true));
    TEST_ASSERT_EQUAL_UINT32(1, codec.events.size());
    TEST_ASSERT_EQUAL_STRING("mic_begin", codec.events[0].c_str());
    TEST_ASSERT_FALSE(codec.speaker_running);

    codec.events.clear();
    arbiter.exit_mic_mode();
    arbiter.play_chirp(ptt::ChirpKind::Stop, true);
    TEST_ASSERT_EQUAL_UINT32(1, codec.events.size());
    TEST_ASSERT_EQUAL_STRING("mic_end", codec.events[0].c_str());
    TEST_ASSERT_FALSE(codec.speaker_running);
}

} // namespace

int main() {
    UNITY_BEGIN();
    RUN_TEST(test_volume_is_hard_clamped_to_70_percent_battery_safe_cap);
    RUN_TEST(test_chirp_patterns_match_spec_frequencies_and_durations);
    RUN_TEST(test_strict_half_duplex_start_and_stop_wait_for_acoustic_duration_and_never_overlap);
    RUN_TEST(test_cancel_and_error_chirps_wait_full_pattern_and_mute_suppresses_speaker);
    return UNITY_END();
}
