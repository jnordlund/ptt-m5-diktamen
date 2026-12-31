#pragma once

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <memory>

#include "audio_metrics.h"
#include "chirp_policy.h"
#include "config.h"
#include "pcm_ring_buffer.h"

namespace ptt {

// Manages the 4 MiB PSRAM ring buffer, strict ES8311 half-duplex switching,
// battery-safe Chirps, and M5.Mic DMA capture on Core 1.
class HandsetAudio {
public:
    HandsetAudio();
    ~HandsetAudio();

    bool begin();

    // Plays Start-Chirp (unless muted) before opening Mic and queueing DMA capture.
    bool start_capture(bool muted);

    // Drains in-flight DMA buffers into the PSRAM ring buffer and ends M5.Mic.
    void stop_capture();

    // Plays a half-duplex Chirp and always powers down M5.Speaker (AW8737 PA) afterwards.
    void play_chirp(ChirpKind kind, bool muted);

    bool is_capturing() const { return capturing_.load(std::memory_order_acquire); }
    size_t consume_captured_bytes();
    float latest_vu_level() const { return latest_vu_level_.load(std::memory_order_acquire); }

    PcmRingBuffer* ring_buffer() { return ring_.get(); }

private:
    class M5CodecAdapter final : public HalfDuplexCodec {
    public:
        explicit M5CodecAdapter(HandsetAudio& owner) : owner_(owner) {}

        bool is_mic_running() const override;
        bool is_mic_recording() const override;
        bool mic_begin() override;
        void mic_end() override;

        bool is_speaker_running() const override;
        bool is_speaker_playing() const override;
        bool speaker_begin() override;
        void speaker_set_volume(uint8_t volume) override;
        void speaker_tone(uint16_t frequency_hz, uint16_t duration_ms) override;
        void speaker_end() override;

        void delay_ms(uint16_t ms) override;

    private:
        HandsetAudio& owner_;
    };

    static void buffer_release_callback(void* args, void* data, size_t length);
    void on_buffer_released(int16_t* samples, size_t sample_count);
    bool queue_dma_buffer(int16_t* buffer, bool use_current_rate);

    uint8_t* psram_storage_ = nullptr;
    std::unique_ptr<PcmRingBuffer> ring_;
    int16_t dma_buffers_[2][config::kDmaChunkSamples] = {};

    M5CodecAdapter codec_;
    HalfDuplexArbiter arbiter_;

    std::atomic<bool> capturing_{false};
    std::atomic<int> in_flight_{0};
    std::atomic<size_t> captured_bytes_delta_{0};
    std::atomic<float> latest_vu_level_{0.0f};
    SessionRmsTracker rms_tracker_;
};

} // namespace ptt
