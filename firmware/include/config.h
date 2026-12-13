#pragma once

#include <cstddef>
#include <cstdint>

namespace ptt::config {

// v1 wire protocol
inline constexpr uint8_t kProtocolVersion = 1;
inline constexpr uint32_t kSampleRateHz = 16000;
inline constexpr size_t kBytesPerSample = 2; // 16-bit signed LE mono PCM
inline constexpr size_t kBytesPerSecond = kSampleRateHz * kBytesPerSample;

// Audio capture & WebSocket framing
inline constexpr uint32_t kDmaChunkMs = 20;
inline constexpr size_t kDmaChunkSamples = (kSampleRateHz * kDmaChunkMs) / 1000; // 320 samples
inline constexpr size_t kDmaChunkBytes = kDmaChunkSamples * kBytesPerSample;     // 640 bytes

inline constexpr uint32_t kWsFrameMs = 40;
inline constexpr size_t kWsFrameSamples = (kSampleRateHz * kWsFrameMs) / 1000;   // 640 samples
inline constexpr size_t kWsFrameBytes = kWsFrameSamples * kBytesPerSample;       // 1280 bytes

// PSRAM ring buffer & Dictation Session limits
inline constexpr size_t kPsramRingBufferBytes = 4U * 1024U * 1024U; // 4 MB (~128 s at 16 kHz)
inline constexpr uint32_t kMaxSessionDurationMs = 60000;            // 60 s hard cap
inline constexpr size_t kMaxSessionBytes =
    (kBytesPerSecond * kMaxSessionDurationMs) / 1000;               // 1,920,000 bytes
inline constexpr uint32_t kPostStopTimeoutMs = 10000;               // 10 s drop timeout after stop

// Bridge discovery & WebSocket keepalive
inline constexpr const char* kMdnsServiceName = "m5ptt";
inline constexpr const char* kMdnsServiceProto = "tcp";
inline constexpr uint32_t kMdnsLookupTimeoutMs = 3000;
inline constexpr uint16_t kDefaultBridgePort = 8765;
inline constexpr const char* kBridgeWsPath = "/ws";

inline constexpr uint32_t kWsHeartbeatIntervalMs = 15000;
inline constexpr uint32_t kWsHeartbeatTimeoutMs = 3000;
inline constexpr uint8_t kWsHeartbeatDisconnectCount = 2;
inline constexpr uint32_t kWsReconnectIntervalMs = 2000;
inline constexpr uint32_t kWifiModemSleepGraceMs = 2000;
inline constexpr uint32_t kWifiModemSleepIdleTickMs = 10;

// UI & backlight timing
inline constexpr uint32_t kResultDisplayMs = 4000;
inline constexpr uint32_t kNoticeDisplayMs = 2000;
inline constexpr uint32_t kIdleBacklightTimeoutMs = 15000;
inline constexpr uint32_t kWakeDisplayDurationMs = 5000;
inline constexpr uint32_t kUiFrameIntervalMs = 33; // ~30 FPS live VU-meter
inline constexpr uint8_t kDisplayBrightnessAwake = 180;
inline constexpr uint8_t kLowBatteryWarningPct = 15;
inline constexpr uint32_t kBatterySampleIntervalMs = 1000;

// NVS preferences (Chirp volume constants live in ptt_core/chirp_policy.h)
inline constexpr const char* kNvsNamespace = "ptt_handset";
inline constexpr const char* kNvsMuteKey = "muted";

} // namespace ptt::config
