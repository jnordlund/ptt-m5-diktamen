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

// Minimal MVP UI durations
inline constexpr uint32_t kResultDisplayMs = 4000;
inline constexpr uint32_t kNoticeDisplayMs = 2000;

// Chirps & NVS preferences
inline constexpr uint8_t kDefaultChirpVolume = 140;      // ~55% (under 178/255 battery cap)
inline constexpr uint8_t kMaxChirpVolume = 178;          // 70% hard battery-safe cap
inline constexpr const char* kNvsNamespace = "ptt_handset";
inline constexpr const char* kNvsMuteKey = "muted";

} // namespace ptt::config
