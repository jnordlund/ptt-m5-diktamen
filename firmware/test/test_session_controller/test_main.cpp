#include <unity.h>

#include <cstdint>
#include <string>
#include <vector>

#include "config.h"
#include "pcm_ring_buffer.h"
#include "protocol.h"
#include "session_controller.h"

namespace {

ptt::BridgeEvent make_hello_event() {
    ptt::BridgeEvent hello{};
    hello.type = ptt::BridgeEventType::Hello;
    hello.protocol_version = 1;
    hello.model = "pianissimo-sv-Q8_0";
    hello.ready = true;
    return hello;
}

void test_online_dictation_session_streams_start_pcm_stop_and_shows_result() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    TEST_ASSERT_EQUAL(ptt::UiPhase::Connecting, ctrl.ui_snapshot(0).phase);

    ctrl.on_bridge_event(make_hello_event(), 100);
    TEST_ASSERT_EQUAL(ptt::UiPhase::Ready, ctrl.ui_snapshot(100).phase);

    // Hold BtnA
    ctrl.on_button_a_down(1000, 84, ring);
    TEST_ASSERT_TRUE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL(ptt::UiPhase::OnAir, ctrl.ui_snapshot(1000).phase);

    // Core 0 sends start first
    auto action = ctrl.next_outbound(1000, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, action.kind);
    TEST_ASSERT_EQUAL_STRING(
        "{\"type\":\"start\",\"session_id\":1,\"sample_rate\":16000,\"battery_pct\":84}",
        action.text.c_str());

    // Core 1 writes three 20 ms chunks (3 * 640 = 1920 B -> one 1280 B frame + 640 B tail)
    std::vector<uint8_t> chunk(640, 0x2A);
    for (int i = 0; i < 3; ++i) {
        const size_t written = ring.write(chunk.data(), chunk.size());
        ctrl.on_audio_captured(written, 1020 + static_cast<uint32_t>(i * 20));
    }

    action = ctrl.next_outbound(1060, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Binary, action.kind);
    TEST_ASSERT_EQUAL_UINT32(1280, action.binary.size());

    // Remaining 640 B stays buffered until either another 640 B arrives or BtnA is released
    action = ctrl.next_outbound(1060, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, action.kind);

    // Release BtnA
    ctrl.on_button_a_up(1080);
    TEST_ASSERT_FALSE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL(ptt::UiPhase::Transcribing, ctrl.ui_snapshot(1080).phase);

    // Core 0 flushes final 640 B tail, then sends stop
    action = ctrl.next_outbound(1080, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Binary, action.kind);
    TEST_ASSERT_EQUAL_UINT32(640, action.binary.size());

    action = ctrl.next_outbound(1080, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, action.kind);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"stop\",\"session_id\":1}", action.text.c_str());

    // Bridge returns Swedish transcript
    ptt::BridgeEvent result{};
    result.type = ptt::BridgeEventType::Result;
    result.session_id = 1;
    result.text = "Hej från Handset!";
    result.latency_ms = 57;
    ctrl.on_bridge_event(result, 1200);

    const auto snap = ctrl.ui_snapshot(1200);
    TEST_ASSERT_EQUAL(ptt::UiPhase::Result, snap.phase);
    TEST_ASSERT_EQUAL_STRING("Hej från Handset!", snap.text.c_str());
    TEST_ASSERT_EQUAL_UINT64(57, snap.latency_ms);

    // After 4 s result timeout, UI returns to Ready
    ctrl.tick(5200, ring);
    TEST_ASSERT_EQUAL(ptt::UiPhase::Ready, ctrl.ui_snapshot(5200).phase);
}

void test_offline_buffering_flushes_in_burst_when_hello_arrives_without_clipping() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    // Press BtnA before Bridge is connected
    ctrl.on_button_a_down(500, 90, ring);
    TEST_ASSERT_TRUE(ctrl.is_capturing());
    const auto offline_snap = ctrl.ui_snapshot(500);
    TEST_ASSERT_EQUAL(ptt::UiPhase::OnAir, offline_snap.phase);
    TEST_ASSERT_TRUE(offline_snap.buffering);

    // Capture 5 * 640 B = 3200 B with recognizable first-syllable marker bytes
    for (int i = 0; i < 5; ++i) {
        std::vector<uint8_t> chunk(640, static_cast<uint8_t>(0x10 + i));
        const size_t written = ring.write(chunk.data(), chunk.size());
        ctrl.on_audio_captured(written, 520 + static_cast<uint32_t>(i * 20));
    }

    // Nothing sent while offline; all 3200 B stay buffered
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(600, ring).kind);
    TEST_ASSERT_EQUAL_UINT32(3200, ring.available());

    // Bridge connects and sends hello -> start + two 1280 B frames burst out in order
    ctrl.on_bridge_event(make_hello_event(), 700);
    TEST_ASSERT_FALSE(ctrl.ui_snapshot(700).buffering);

    const auto start_action = ctrl.next_outbound(700, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, start_action.kind);
    TEST_ASSERT_EQUAL_STRING(
        "{\"type\":\"start\",\"session_id\":1,\"sample_rate\":16000,\"battery_pct\":90}",
        start_action.text.c_str());

    const auto frame1 = ctrl.next_outbound(700, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Binary, frame1.kind);
    TEST_ASSERT_EQUAL_UINT32(1280, frame1.binary.size());
    TEST_ASSERT_EQUAL_UINT8(0x10, frame1.binary[0]);   // First syllable preserved!
    TEST_ASSERT_EQUAL_UINT8(0x11, frame1.binary[640]);

    const auto frame2 = ctrl.next_outbound(700, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Binary, frame2.kind);
    TEST_ASSERT_EQUAL_UINT32(1280, frame2.binary.size());
    TEST_ASSERT_EQUAL_UINT8(0x12, frame2.binary[0]);
    TEST_ASSERT_EQUAL_UINT8(0x13, frame2.binary[640]);

    // Release BtnA -> remaining 640 B tail + stop
    ctrl.on_button_a_up(750);
    const auto tail = ctrl.next_outbound(750, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Binary, tail.kind);
    TEST_ASSERT_EQUAL_UINT32(640, tail.binary.size());
    TEST_ASSERT_EQUAL_UINT8(0x14, tail.binary[0]);

    const auto stop_action = ctrl.next_outbound(750, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, stop_action.kind);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"stop\",\"session_id\":1}", stop_action.text.c_str());
}

void test_reaching_120s_cap_auto_stops_and_waits_for_capture_drain_and_release() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    ctrl.on_bridge_event(make_hello_event(), 0);

    ctrl.on_button_a_down(1000, 75, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, ctrl.next_outbound(1000, ring).kind);

    // Just before 120 s -> still capturing
    ctrl.tick(120999, ring);
    TEST_ASSERT_TRUE(ctrl.is_capturing());

    // At 120 s -> capture stops, but stop frame waits until DMA drain confirms on_capture_stopped
    ctrl.tick(121000, ring);
    TEST_ASSERT_FALSE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL(ptt::UiPhase::Transcribing, ctrl.ui_snapshot(121000).phase);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(121000, ring).kind);

    // Final 20 ms DMA buffer arrives before stop_capture() finishes
    std::vector<uint8_t> tail_chunk(640, 0x77);
    ring.write(tail_chunk.data(), tail_chunk.size());
    ctrl.on_capture_stopped(121020);

    const auto tail_action = ctrl.next_outbound(121020, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Binary, tail_action.kind);
    TEST_ASSERT_EQUAL_UINT32(640, tail_action.binary.size());

    const auto stop_action = ctrl.next_outbound(121020, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, stop_action.kind);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"stop\",\"session_id\":1}", stop_action.text.c_str());

    // Even if result arrives while user is still holding BtnA, new session won't start until release
    ptt::BridgeEvent result{};
    result.type = ptt::BridgeEventType::Result;
    result.session_id = 1;
    result.text = "Lång diktering.";
    ctrl.on_bridge_event(result, 121100);

    ctrl.on_button_a_down(121200, 75, ring);
    TEST_ASSERT_FALSE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL_UINT64(1, ctrl.active_session_id());

    // Release and press again -> starts session 2
    ctrl.on_button_a_up(121300);
    ctrl.on_button_a_down(121400, 75, ring);
    TEST_ASSERT_TRUE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL_UINT64(2, ctrl.active_session_id());
}

void test_two_minutes_offline_flush_in_order_on_reconnect() {
    using namespace ptt::config;
    std::vector<uint8_t> storage(kPsramRingBufferBytes);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;
    ctrl.on_button_a_down(0, 80, ring);
    std::vector<uint8_t> chunk(kDmaChunkBytes);
    for (uint32_t i = 0; i < 6000; ++i) {
        TEST_ASSERT_TRUE(ctrl.is_capturing());
        chunk.assign(kDmaChunkBytes, static_cast<uint8_t>(i));
        const size_t written = ring.write(chunk.data(), chunk.size());
        TEST_ASSERT_EQUAL_UINT32(chunk.size(), written);
        ctrl.on_audio_captured(written, (i + 1) * kDmaChunkMs);
    }
    TEST_ASSERT_FALSE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL_UINT32(120000, kMaxSessionDurationMs);
    TEST_ASSERT_EQUAL_UINT32(3840000, kMaxSessionBytes);
    TEST_ASSERT_EQUAL_UINT32(kMaxSessionBytes, ring.available());
    TEST_ASSERT_EQUAL_UINT32(354304, ring.free_space());
    ctrl.on_capture_stopped(120000);
    ctrl.on_button_a_up(120001);

    // Reconnect just inside the existing 10 s window. Check every 20 ms chunk.
    constexpr uint32_t reconnect_ms = 129999;
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(reconnect_ms, ring).kind);
    ctrl.on_bridge_event(make_hello_event(), reconnect_ms);
    TEST_ASSERT_TRUE(ctrl.next_outbound(reconnect_ms, ring).is_start);
    for (uint32_t i = 0; i < 3000; ++i) {
        const auto frame = ctrl.next_outbound(reconnect_ms, ring);
        TEST_ASSERT_EQUAL_UINT32(kWsFrameBytes, frame.binary.size());
        for (size_t half = 0; half < 2; ++half) {
            chunk.assign(kDmaChunkBytes, static_cast<uint8_t>(i * 2 + half));
            TEST_ASSERT_EQUAL_UINT8_ARRAY(chunk.data(), frame.binary.data() + half * chunk.size(),
                                          chunk.size());
        }
    }
    const auto stop = ctrl.next_outbound(reconnect_ms, ring);
    TEST_ASSERT_EQUAL_STRING(R"({"type":"stop","session_id":1})", stop.text.c_str());
    // Keep the PCM available until the Bridge confirms delivery.
    TEST_ASSERT_EQUAL_UINT32(kMaxSessionBytes, ring.available());
}

void test_disconnect_over_10s_requires_confirmation_without_losing_audio() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    // Dictate while offline and release at t=2000
    ctrl.on_button_a_down(1000, 80, ring);
    std::vector<uint8_t> chunk(1280, 0x55);
    const size_t written = ring.write(chunk.data(), chunk.size());
    ctrl.on_audio_captured(written, 1500);
    ctrl.on_button_a_up(2000);

    // At t=11999 (9.999 s after stop) -> still waiting
    ctrl.tick(11999, ring);
    TEST_ASSERT_EQUAL(ptt::UiPhase::Transcribing, ctrl.ui_snapshot(11999).phase);
    TEST_ASSERT_EQUAL_UINT32(1280, ring.available());

    // At ten seconds automatic delivery expires. Pressing A offline cannot overwrite the recording.
    ctrl.tick(12000, ring);
    TEST_ASSERT_EQUAL_UINT32(1280, ring.available());
    TEST_ASSERT_FALSE(ctrl.is_quiescent());
    ctrl.on_button_a_down(13000, 70, ring);
    ctrl.on_button_a_up(13100);
    ctrl.on_bridge_event(make_hello_event(), 15000);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(15000, ring).kind);
    ctrl.on_button_a_down(15100, 70, ring);
    TEST_ASSERT_FALSE(ctrl.is_capturing());
    ctrl.on_button_a_up(15200);
    TEST_ASSERT_TRUE(ctrl.next_outbound(15200, ring).is_start);
    const auto replay = ctrl.next_outbound(15200, ring);
    TEST_ASSERT_EQUAL_UINT32(chunk.size(), replay.binary.size());
    TEST_ASSERT_EQUAL_UINT8_ARRAY(chunk.data(), replay.binary.data(), chunk.size());
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"stop\",\"session_id\":1}",
                             ctrl.next_outbound(15200, ring).text.c_str());
}

void test_lost_stop_reply_retries_only_with_the_same_bridge_worker() {
    std::vector<uint8_t> storage(4096);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionConfig cfg;
    cfg.boot_id = 123;
    ptt::SessionController ctrl(cfg);
    auto hello = ptt::parse_bridge_message(
        R"({"type":"hello","ready":true,"v":1,"bridge_id":18446744073709551614})");
    TEST_ASSERT_TRUE(hello.has_value());
    TEST_ASSERT_TRUE(hello->bridge_id.has_value());
    TEST_ASSERT_EQUAL_UINT64(UINT64_MAX - 1, *hello->bridge_id);
    ctrl.on_bridge_event(*hello, 100);
    ctrl.on_button_a_down(100, 80, ring);
    std::vector<uint8_t> chunk(640, 0x73);
    ring.write(chunk.data(), chunk.size());
    ctrl.on_button_a_up(200);
    for (uint32_t now : {200U, 500U}) {
        ctrl.on_bridge_event(*hello, now);
        TEST_ASSERT_TRUE(ctrl.next_outbound(now, ring).is_start);
        const auto pcm = ctrl.next_outbound(now, ring);
        TEST_ASSERT_TRUE(pcm.binary == chunk);
        const auto stop = ctrl.next_outbound(now, ring);
        TEST_ASSERT_EQUAL_STRING(R"({"type":"stop","session_id":1,"boot_id":123})",
                                 stop.text.c_str());
        ctrl.on_button_a_down(now + 1, 80, ring);
        TEST_ASSERT_FALSE(ctrl.is_capturing());
        ctrl.on_button_a_up(now + 2);
        ctrl.on_bridge_disconnected(now + 3, ring);
        ctrl.on_bridge_disconnected(now + 4, ring);
    }

    hello->bridge_id = 999;
    ctrl.on_bridge_event(*hello, 900);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(900, ring).kind);
    TEST_ASSERT_EQUAL_STRING("Check Mac first", ctrl.ui_snapshot(900).text.c_str());
    ctrl.on_button_b_down(1000, ring);
    TEST_ASSERT_FALSE(ctrl.on_button_b_single_click(true));
    TEST_ASSERT_EQUAL_UINT32(0, ring.available());
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(1100, ring).kind);
    ctrl.on_button_a_down(1200, 80, ring);
    TEST_ASSERT_TRUE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL_UINT64(2, ctrl.active_session_id());
}

void test_legacy_bridge_requires_confirmation_and_never_replays_enter() {
    std::vector<uint8_t> storage(4096);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;
    ctrl.on_bridge_event(make_hello_event(), 0);
    ctrl.on_button_a_down(100, 80, ring);
    std::vector<uint8_t> chunk(1280, 0x42);
    ctrl.on_audio_captured(ring.write(chunk.data(), chunk.size()), 140);
    ctrl.on_button_a_up(200);
    TEST_ASSERT_TRUE(ctrl.next_outbound(200, ring).is_start);
    TEST_ASSERT_TRUE(ctrl.next_outbound(200, ring).binary == chunk);
    TEST_ASSERT_EQUAL_STRING(R"({"type":"stop","session_id":1})",
                             ctrl.next_outbound(200, ring).text.c_str());
    TEST_ASSERT_TRUE(ctrl.on_button_b_single_click(true));

    ctrl.on_bridge_disconnected(210, ring);
    ctrl.on_bridge_event(make_hello_event(), 300);
    TEST_ASSERT_TRUE(ctrl.is_buffered());
    TEST_ASSERT_EQUAL_STRING("Check Mac first", ctrl.ui_snapshot(300).text.c_str());
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(300, ring).kind);

    ctrl.on_button_a_down(400, 80, ring);
    ctrl.on_button_a_up(410);
    TEST_ASSERT_TRUE(ctrl.next_outbound(410, ring).is_start);
    TEST_ASSERT_TRUE(ctrl.next_outbound(410, ring).binary == chunk);
    TEST_ASSERT_EQUAL_STRING(R"({"type":"stop","session_id":1})",
                             ctrl.next_outbound(410, ring).text.c_str());
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(410, ring).kind);
}

void test_full_length_replay_wraps_in_psram_and_preserves_every_frame() {
    TEST_ASSERT_EQUAL_UINT32(120000, ptt::config::kMaxSessionDurationMs);
    TEST_ASSERT_EQUAL_UINT32(3840000, ptt::config::kMaxSessionBytes);
    std::vector<uint8_t> storage(ptt::config::kPsramRingBufferBytes);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    // Start just before the end of the ring so the first frame itself wraps.
    std::vector<uint8_t> chunk(640);
    while (ring.free_space() > chunk.size()) {
        ring.write(chunk.data(), chunk.size());
    }
    ring.discard();
    ptt::SessionController ctrl;
    ctrl.on_bridge_event(make_hello_event(), 0);
    ctrl.on_button_a_down(0, 80, ring);
    TEST_ASSERT_TRUE(ctrl.next_outbound(0, ring).is_start);
    for (uint32_t i = 0; i < 6000; ++i) {
        TEST_ASSERT_TRUE(ctrl.is_capturing());
        chunk.assign(640, static_cast<uint8_t>(i));
        const auto written = ring.write(chunk.data(), chunk.size());
        TEST_ASSERT_EQUAL_UINT32(chunk.size(), written);
        ctrl.on_audio_captured(written, (i + 1) * 20);
        if (i == 5249) ctrl.on_bridge_disconnected(105000, ring);
        (void)ctrl.next_outbound((i + 1) * 20, ring);
    }
    TEST_ASSERT_FALSE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL_UINT32(354304, ring.free_space());
    ctrl.on_capture_stopped(120000);
    ctrl.on_button_a_up(120001);
    ctrl.on_bridge_event(make_hello_event(), 121000);
    TEST_ASSERT_TRUE(ctrl.next_outbound(121000, ring).is_start);
    for (uint32_t i = 0; i < 3000; ++i) {
        const auto frame = ctrl.next_outbound(121000, ring);
        TEST_ASSERT_EQUAL_UINT32(1280, frame.binary.size());
        for (size_t half = 0; half < 2; ++half) {
            chunk.assign(640, static_cast<uint8_t>(i * 2 + half));
            TEST_ASSERT_EQUAL_UINT8_ARRAY(chunk.data(), frame.binary.data() + half * 640, 640);
        }
    }
    TEST_ASSERT_EQUAL_STRING(R"({"type":"stop","session_id":1})",
                             ctrl.next_outbound(122000, ring).text.c_str());
    TEST_ASSERT_EQUAL_UINT32(3840000, ring.available());
    ptt::BridgeEvent result{};
    result.type = ptt::BridgeEventType::Result;
    result.session_id = 1;
    ctrl.on_bridge_event(result, 123000);
    ctrl.tick(123000, ring);
    TEST_ASSERT_EQUAL_UINT32(0, ring.available());
}

void test_connected_session_is_not_aborted_by_10s_offline_drop_timer() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    ctrl.on_bridge_event(make_hello_event(), 0);
    ctrl.on_button_a_down(100, 80, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, ctrl.next_outbound(100, ring).kind);
    ctrl.on_button_a_up(200);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, ctrl.next_outbound(200, ring).kind);

    // Bridge stays connected and takes 12 s to finish a long transcription
    ctrl.tick(12500, ring);
    TEST_ASSERT_EQUAL(ptt::UiPhase::Transcribing, ctrl.ui_snapshot(12500).phase);

    ptt::BridgeEvent result{};
    result.type = ptt::BridgeEventType::Result;
    result.session_id = 1;
    result.text = "Klar efter lång transkribering.";
    result.latency_ms = 12300;
    ctrl.on_bridge_event(result, 12600);
    TEST_ASSERT_EQUAL(ptt::UiPhase::Result, ctrl.ui_snapshot(12600).phase);
}

void test_failed_start_send_preserves_buffered_audio_for_reconnect() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    ctrl.on_bridge_event(make_hello_event(), 0);
    ctrl.on_button_a_down(100, 80, ring);
    std::vector<uint8_t> chunk(1280, 0x42);
    ring.write(chunk.data(), chunk.size());

    // start dequeued, but WebSocket sendTXT fails before any PCM left PSRAM
    const auto start1 = ctrl.next_outbound(100, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, start1.kind);
    TEST_ASSERT_TRUE(start1.is_start);

    ctrl.on_bridge_disconnected(120, ring);

    // Capture continues without losing buffered audio
    TEST_ASSERT_TRUE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL_UINT32(1280, ring.available());

    // Reconnect -> re-sends start and flushes intact PCM from byte 0
    ctrl.on_bridge_event(make_hello_event(), 500);
    const auto start2 = ctrl.next_outbound(500, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, start2.kind);
    TEST_ASSERT_TRUE(start2.is_start);

    const auto pcm = ctrl.next_outbound(500, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Binary, pcm.kind);
    TEST_ASSERT_EQUAL_UINT32(1280, pcm.binary.size());
    TEST_ASSERT_EQUAL_UINT8(0x42, pcm.binary[0]);
}

void test_quiescent_only_when_idle_without_queued_work_even_if_bridge_absent() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    // No Bridge yet, nothing happening -> radio may sleep
    TEST_ASSERT_TRUE(ctrl.is_quiescent());
    TEST_ASSERT_FALSE(ctrl.is_idle_for_power_save());

    // Capturing offline is never quiescent
    ctrl.on_button_a_down(100, 80, ring);
    TEST_ASSERT_FALSE(ctrl.is_quiescent());
    ctrl.on_button_a_up(200);
    TEST_ASSERT_FALSE(ctrl.is_quiescent()); // draining, waiting for Bridge

    // Bridge returns, buffered session is sent and answered
    ctrl.on_bridge_event(make_hello_event(), 300);
    while (ctrl.next_outbound(300, ring).kind != ptt::OutboundKind::None) {
    }
    ptt::BridgeEvent empty{};
    empty.type = ptt::BridgeEventType::Empty;
    empty.session_id = 1;
    empty.empty_reason = ptt::EmptyReason::Silence;
    ctrl.on_bridge_event(empty, 400);
    TEST_ASSERT_FALSE(ctrl.is_quiescent()); // notice still on screen

    ctrl.tick(400 + 2000, ring);
    TEST_ASSERT_TRUE(ctrl.is_quiescent());
}

void test_bridge_empty_and_mid_session_disconnect_surface_clean_states() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    ctrl.on_bridge_event(make_hello_event(), 0);

    // Session 1 returns empty(silence)
    ctrl.on_button_a_down(100, 80, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, ctrl.next_outbound(100, ring).kind);
    ctrl.on_button_a_up(200);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, ctrl.next_outbound(200, ring).kind);

    ptt::BridgeEvent empty{};
    empty.type = ptt::BridgeEventType::Empty;
    empty.session_id = 1;
    empty.empty_reason = ptt::EmptyReason::Silence;
    ctrl.on_bridge_event(empty, 250);
    TEST_ASSERT_EQUAL(ptt::UiPhase::Empty, ctrl.ui_snapshot(250).phase);
    TEST_ASSERT_EQUAL_STRING("Silence", ctrl.ui_snapshot(250).text.c_str());

    // Session 2 loses the socket after one frame, then again while draining.
    ctrl.on_button_a_down(500, 80, ring);
    TEST_ASSERT_TRUE(ctrl.next_outbound(500, ring).is_start);
    std::vector<uint8_t> chunk(1280, 0x33);
    ring.write(chunk.data(), chunk.size());
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Binary, ctrl.next_outbound(550, ring).kind);
    ctrl.on_bridge_disconnected(600, ring);
    TEST_ASSERT_TRUE(ctrl.is_capturing());
    TEST_ASSERT_TRUE(ctrl.ui_snapshot(600).buffering);
    std::vector<uint8_t> tail(640, 0x44);
    ring.write(tail.data(), tail.size());
    ctrl.on_button_a_up(700);
    for (uint32_t now : {800U, 10699U}) {
        ctrl.on_bridge_event(make_hello_event(), now);
        TEST_ASSERT_TRUE(ctrl.next_outbound(now, ring).is_start);
        const auto first = ctrl.next_outbound(now, ring);
        TEST_ASSERT_EQUAL_UINT32(chunk.size(), first.binary.size());
        TEST_ASSERT_EQUAL_UINT8_ARRAY(chunk.data(), first.binary.data(), chunk.size());
        const auto last = ctrl.next_outbound(now, ring);
        TEST_ASSERT_EQUAL_UINT32(tail.size(), last.binary.size());
        TEST_ASSERT_EQUAL_UINT8_ARRAY(tail.data(), last.binary.data(), tail.size());
        if (now == 800) ctrl.on_bridge_disconnected(now, ring);
    }
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"stop\",\"session_id\":2}",
                             ctrl.next_outbound(10699, ring).text.c_str());
}

void test_button_b_mid_session_cancels_discards_audio_sends_cancel_and_locks_btn_a() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    ctrl.on_bridge_event(make_hello_event(), 0);

    // Start Dictation Session and send start to Bridge
    ctrl.on_button_a_down(1000, 82, ring);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Start, ctrl.take_pending_chirp());
    const auto start = ctrl.next_outbound(1000, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, start.kind);

    std::vector<uint8_t> chunk(1280, 0xAB);
    const size_t written = ring.write(chunk.data(), chunk.size());
    ctrl.on_audio_captured(written, 1040);
    TEST_ASSERT_EQUAL_UINT32(1280, ring.available());

    // Press BtnB while holding BtnA -> cancels session immediately
    ctrl.on_button_b_down(1100, ring);
    TEST_ASSERT_FALSE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL_UINT32(0, ring.available());
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Cancel, ctrl.take_pending_chirp());

    const auto cancel_snap = ctrl.ui_snapshot(1100);
    TEST_ASSERT_EQUAL(ptt::UiPhase::Cancelled, cancel_snap.phase);
    TEST_ASSERT_EQUAL_STRING("Cancelled", cancel_snap.text.c_str());

    // Core 0 sends cancel frame (and never sends stop or discarded PCM)
    const auto cancel_action = ctrl.next_outbound(1100, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, cancel_action.kind);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"cancel\",\"session_id\":1}", cancel_action.text.c_str());
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(1100, ring).kind);

    // BtnA cannot start a new session until released
    ctrl.on_button_a_down(1200, 82, ring);
    TEST_ASSERT_FALSE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL_UINT64(1, ctrl.active_session_id());

    // Releasing BtnA clears lockout without sending stop or Stop-Chirp
    ctrl.on_button_a_up(1300);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::None, ctrl.take_pending_chirp());
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(1300, ring).kind);

    // Pressing BtnA again starts session 2 cleanly
    ctrl.on_button_a_down(1400, 82, ring);
    TEST_ASSERT_TRUE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL_UINT64(2, ctrl.active_session_id());
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Start, ctrl.take_pending_chirp());
}

void test_chirp_triggers_for_stop_120s_cap_error_and_offline_cancel() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    ctrl.on_bridge_event(make_hello_event(), 0);

    // 1. Normal BtnA release queues Stop-Chirp
    ctrl.on_button_a_down(100, 80, ring);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Start, ctrl.take_pending_chirp());
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, ctrl.next_outbound(100, ring).kind);
    ctrl.on_button_a_up(250);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Stop, ctrl.take_pending_chirp());
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, ctrl.next_outbound(250, ring).kind);

    // Bridge error queues Error-Chirp
    ptt::BridgeEvent err{};
    err.type = ptt::BridgeEventType::Error;
    err.session_id = 1;
    err.error_code = "paste_failed";
    err.error_message = "Paste fel";
    ctrl.on_bridge_event(err, 300);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Error, ctrl.take_pending_chirp());

    // 2. Reaching 120 s cap queues Error-Chirp; releasing BtnA afterwards does not queue Stop-Chirp
    ctrl.tick(2500, ring); // Clear error banner
    ctrl.on_button_a_down(3000, 80, ring);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Start, ctrl.take_pending_chirp());
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, ctrl.next_outbound(3000, ring).kind);
    ctrl.tick(123000, ring);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Error, ctrl.take_pending_chirp());
    ctrl.on_button_a_up(123100);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::None, ctrl.take_pending_chirp());

    // 3. Offline cancel discards audio without sending start or cancel on reconnect
    ctrl.on_capture_stopped(123110);
    ctrl.on_bridge_disconnected(123200, ring);
    ctrl.on_button_b_down(123300, ring);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Cancel, ctrl.take_pending_chirp());
    ctrl.tick(126000, ring); // Clear cancellation banner -> Idle

    ctrl.on_button_a_down(127000, 80, ring);
    TEST_ASSERT_TRUE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Start, ctrl.take_pending_chirp());
    std::vector<uint8_t> chunk(1280, 0xCC);
    ring.write(chunk.data(), chunk.size());
    ctrl.on_button_b_down(127100, ring);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Cancel, ctrl.take_pending_chirp());
    TEST_ASSERT_EQUAL_UINT32(0, ring.available());

    ctrl.on_bridge_event(make_hello_event(), 127200);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(127200, ring).kind);
}

void test_button_b_double_click_toggles_mute_while_idle_and_suppresses_chirps() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    TEST_ASSERT_FALSE(ctrl.is_muted());
    TEST_ASSERT_FALSE(ctrl.ui_snapshot(0).muted);

    // Restoring persisted mute state at boot suppresses all Chirps
    ctrl.set_muted(true);
    TEST_ASSERT_TRUE(ctrl.is_muted());
    TEST_ASSERT_TRUE(ctrl.ui_snapshot(0).muted);

    ctrl.on_bridge_event(make_hello_event(), 10);
    ctrl.on_button_a_down(100, 80, ring);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::None, ctrl.take_pending_chirp());

    // Double-click while capturing is ignored
    TEST_ASSERT_FALSE(ctrl.on_button_b_double_click());
    TEST_ASSERT_TRUE(ctrl.is_muted());

    // Cancel while muted suppresses Cancel-Chirp; double-click during Cancelled banner is ignored
    ctrl.on_button_b_down(150, ring);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::None, ctrl.take_pending_chirp());
    TEST_ASSERT_FALSE(ctrl.on_button_b_double_click());
    TEST_ASSERT_TRUE(ctrl.is_muted());

    // Return to Idle -> double-click unmutes without replaying stale Chirps
    ctrl.on_button_a_up(200);
    ctrl.tick(2500, ring);
    TEST_ASSERT_TRUE(ctrl.on_button_b_double_click());
    TEST_ASSERT_FALSE(ctrl.is_muted());
    TEST_ASSERT_FALSE(ctrl.ui_snapshot(2500).muted);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::None, ctrl.take_pending_chirp());

    // Next session emits Start-Chirp normally
    ctrl.on_button_a_down(2600, 80, ring);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Start, ctrl.take_pending_chirp());
}

void test_cancel_at_120s_cap_race_and_capture_start_failure_never_paste() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    ctrl.on_bridge_event(make_hello_event(), 0);

    // 1. 120 s cap enters StoppingCapture; pressing BtnB before DMA drain still cancels (no stop!)
    ctrl.on_button_a_down(1000, 80, ring);
    (void)ctrl.take_pending_chirp();
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, ctrl.next_outbound(1000, ring).kind);
    std::vector<uint8_t> chunk(1280, 0x99);
    ring.write(chunk.data(), chunk.size());

    ctrl.tick(121000, ring); // Enters StoppingCapture
    TEST_ASSERT_FALSE(ctrl.is_capturing());
    (void)ctrl.take_pending_chirp();

    ctrl.on_button_b_down(121005, ring);
    TEST_ASSERT_EQUAL(ptt::UiPhase::Cancelled, ctrl.ui_snapshot(121005).phase);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Cancel, ctrl.take_pending_chirp());
    TEST_ASSERT_EQUAL_UINT32(0, ring.available());

    const auto cancel_action = ctrl.next_outbound(121005, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, cancel_action.kind);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"cancel\",\"session_id\":1}", cancel_action.text.c_str());

    // Releasing BtnA afterwards must NOT send stop
    ctrl.on_button_a_up(121050);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(121050, ring).kind);

    // 2. Hardware capture start failure exits Capturing, triggers Error-Chirp, and locks BtnA
    ctrl.tick(124000, ring);
    ctrl.on_button_a_down(125000, 80, ring);
    (void)ctrl.take_pending_chirp();
    ctrl.on_capture_start_failed(125010, ring);
    TEST_ASSERT_FALSE(ctrl.is_capturing());
    TEST_ASSERT_EQUAL(ptt::UiPhase::Error, ctrl.ui_snapshot(125010).phase);
    TEST_ASSERT_EQUAL(ptt::ChirpKind::Error, ctrl.take_pending_chirp());
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(125010, ring).kind);

    ctrl.on_button_a_down(125050, 80, ring);
    TEST_ASSERT_FALSE(ctrl.is_capturing());
    ctrl.on_button_a_up(125100);
}

void test_button_b_single_click_sends_enter_when_awake_and_guards_sleep_and_cancel() {
    std::vector<uint8_t> storage(16384, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());
    ptt::SessionController ctrl;

    // Offline -> single click never queues stale enter
    TEST_ASSERT_FALSE(ctrl.on_button_b_single_click(true));
    ctrl.on_bridge_event(make_hello_event(), 100);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(100, ring).kind);

    // Asleep (screen_awake == false) -> never sends enter (reserved for waking screen)
    TEST_ASSERT_FALSE(ctrl.on_button_b_single_click(false));
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(200, ring).kind);

    // Awake & Ready -> emits {"type":"enter"}
    TEST_ASSERT_TRUE(ctrl.on_button_b_single_click(true));
    const auto enter_action = ctrl.next_outbound(300, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, enter_action.kind);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"enter\"}", enter_action.text.c_str());
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(300, ring).kind);

    // Rapid BtnA release -> BtnB click while draining sends stop BEFORE enter
    ctrl.on_button_a_down(1000, 80, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, ctrl.next_outbound(1000, ring).kind); // start
    ctrl.on_button_a_up(1100);
    TEST_ASSERT_TRUE(ctrl.on_button_b_single_click(true));
    const auto stop_first = ctrl.next_outbound(1120, ring);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"stop\",\"session_id\":1}", stop_first.text.c_str());
    const auto enter_after = ctrl.next_outbound(1120, ring);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"enter\"}", enter_after.text.c_str());

    // BtnB cancel press suppresses the following release single-click so cancel never sends enter
    ptt::BridgeEvent res{};
    res.type = ptt::BridgeEventType::Result;
    res.session_id = 1;
    res.text = "Klar.";
    ctrl.on_bridge_event(res, 1200);

    ctrl.on_button_a_down(1300, 80, ring);
    TEST_ASSERT_EQUAL(ptt::OutboundKind::Text, ctrl.next_outbound(1300, ring).kind); // start
    ctrl.on_button_b_down(1350, ring); // cancel!
    const auto cancel_action = ctrl.next_outbound(1350, ring);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"cancel\",\"session_id\":2}", cancel_action.text.c_str());
    ctrl.on_button_a_up(1400);

    // M5Unified emits wasSingleClicked() ~500 ms after BtnB release -> swallowed even if
    // a new quick BtnA press happens before the delayed click event arrives!
    ctrl.on_button_a_down(1450, 80, ring);
    (void)ctrl.next_outbound(1450, ring); // start session 3
    ctrl.on_button_a_up(1500);
    TEST_ASSERT_FALSE(ctrl.on_button_b_single_click(true));
    const auto stop3 = ctrl.next_outbound(1500, ring);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"stop\",\"session_id\":3}", stop3.text.c_str());
    TEST_ASSERT_EQUAL(ptt::OutboundKind::None, ctrl.next_outbound(1600, ring).kind);

    // Subsequent intentional BtnB press + single-click works again immediately
    ctrl.on_button_b_down(1950, ring);
    TEST_ASSERT_TRUE(ctrl.on_button_b_single_click(true));
    const auto enter_again = ctrl.next_outbound(2000, ring);
    TEST_ASSERT_EQUAL_STRING("{\"type\":\"enter\"}", enter_again.text.c_str());
}

} // namespace

int main() {
    UNITY_BEGIN();
    RUN_TEST(test_online_dictation_session_streams_start_pcm_stop_and_shows_result);
    RUN_TEST(test_offline_buffering_flushes_in_burst_when_hello_arrives_without_clipping);
    RUN_TEST(test_reaching_120s_cap_auto_stops_and_waits_for_capture_drain_and_release);
    RUN_TEST(test_two_minutes_offline_flush_in_order_on_reconnect);
    RUN_TEST(test_disconnect_over_10s_requires_confirmation_without_losing_audio);
    RUN_TEST(test_legacy_bridge_requires_confirmation_and_never_replays_enter);
    RUN_TEST(test_full_length_replay_wraps_in_psram_and_preserves_every_frame);
    RUN_TEST(test_lost_stop_reply_retries_only_with_the_same_bridge_worker);
    RUN_TEST(test_connected_session_is_not_aborted_by_10s_offline_drop_timer);
    RUN_TEST(test_failed_start_send_preserves_buffered_audio_for_reconnect);
    RUN_TEST(test_quiescent_only_when_idle_without_queued_work_even_if_bridge_absent);
    RUN_TEST(test_bridge_empty_and_mid_session_disconnect_surface_clean_states);
    RUN_TEST(test_button_b_mid_session_cancels_discards_audio_sends_cancel_and_locks_btn_a);
    RUN_TEST(test_chirp_triggers_for_stop_120s_cap_error_and_offline_cancel);
    RUN_TEST(test_button_b_double_click_toggles_mute_while_idle_and_suppresses_chirps);
    RUN_TEST(test_cancel_at_120s_cap_race_and_capture_start_failure_never_paste);
    RUN_TEST(test_button_b_single_click_sends_enter_when_awake_and_guards_sleep_and_cancel);
    return UNITY_END();
}
