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
inline constexpr size_t kPsramRingBufferBytes = 4U * 1024U * 1024U; // 4 MiB (~131 s at 16 kHz)
inline constexpr uint32_t kMaxSessionSeconds = 120;
inline constexpr uint32_t kMaxSessionDurationMs = kMaxSessionSeconds * 1000U;
inline constexpr size_t kMaxSessionBytes = kBytesPerSecond * kMaxSessionSeconds; // 3,840,000 bytes
inline constexpr uint32_t kPostStopTimeoutMs = 10000;               // automatic retry window after release

static_assert(kMaxSessionBytes + 2 * kDmaChunkBytes <= kPsramRingBufferBytes,
              "PSRAM must retain the whole session and both in-flight DMA buffers");

// Bridge discovery & WebSocket keepalive
inline constexpr const char* kMdnsServiceName = "m5ptt";
inline constexpr const char* kMdnsServiceProto = "tcp";
inline constexpr uint32_t kMdnsLookupTimeoutMs = 3000;
inline constexpr uint16_t kDefaultBridgePort = 8765;
inline constexpr const char* kBridgeWsPath = "/ws";

// Each ping wakes the radio out of modem sleep; 45 s keeps a dead Bridge detectable in < 1 min.
inline constexpr uint32_t kWsHeartbeatIntervalMs = 45000;
inline constexpr uint32_t kWsHeartbeatTimeoutMs = 3000;
inline constexpr uint8_t kWsHeartbeatDisconnectCount = 2;
inline constexpr uint32_t kWsReconnectIntervalMs = 2000;
inline constexpr uint32_t kWifiModemSleepGraceMs = 2000;
inline constexpr uint32_t kWifiModemSleepIdleTickMs = 50; // net task tick in modem sleep; long enough for light sleep

// Power budget: CPU clock, task cadence, and retry backoff when Wi-Fi/Bridge are absent.
inline constexpr uint32_t kCpuFrequencyMhz = 80;           // 240 MHz default runs hot for no gain
inline constexpr uint32_t kNetActiveTickMs = 5;            // net task tick while radio is awake
inline constexpr uint32_t kMainLoopActiveTickMs = 5;       // main loop while screen on / audio busy
inline constexpr uint32_t kMainLoopIdleTickMs = 50;        // main loop while screen asleep & idle (lets light sleep last)
inline constexpr uint32_t kRediscoveryBackoffMaxMs = 30000; // Bridge mDNS retry cap (starts at kWsReconnectIntervalMs)
inline constexpr uint32_t kWifiRetryInitialMs = 1000;
inline constexpr uint32_t kWifiRetryBackoffMaxMs = 60000;
// Deep sleep after 20 min without button presses, on battery only
// (override with -DPTT_DEEP_SLEEP_AFTER_IDLE_MS for testing).
#ifdef PTT_DEEP_SLEEP_AFTER_IDLE_MS
inline constexpr uint32_t kDeepSleepAfterIdleMs = PTT_DEEP_SLEEP_AFTER_IDLE_MS;
#else
inline constexpr uint32_t kDeepSleepAfterIdleMs = 20U * 60U * 1000U;
#endif
inline constexpr uint32_t kDeepSleepShutdownTimeoutMs = 3000; // wait for the net task to park Wi-Fi
inline constexpr uint32_t kFastReconnectTimeoutMs = 3000;   // direct rejoin of last AP before falling back to a scan
inline constexpr uint32_t kPowerDiagIntervalMs = 10000;    // only with -DPTT_POWER_DIAG=1

// UI & backlight timing
inline constexpr uint32_t kResultDisplayMs = 4000;
inline constexpr uint32_t kNoticeDisplayMs = 2000;
inline constexpr uint32_t kBacklightDimAfterMs = 5000;   // full brightness this long after activity
inline constexpr uint32_t kBacklightOffAfterMs = 30000;  // then dimmed until this, then off
inline constexpr uint32_t kUiFrameIntervalMs = 33; // ~30 FPS live VU-meter
inline constexpr uint8_t kDisplayBrightnessAwake = 160;
inline constexpr uint8_t kDisplayBrightnessDim = 25;
inline constexpr uint8_t kLowBatteryWarningPct = 15;
inline constexpr uint32_t kBatterySampleIntervalMs = 1000;

// NVS preferences (Chirp volume constants live in ptt_core/chirp_policy.h)
inline constexpr const char* kNvsNamespace = "ptt_handset";
inline constexpr const char* kNvsMuteKey = "muted";

} // namespace ptt::config
