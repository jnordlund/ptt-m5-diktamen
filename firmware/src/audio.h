#pragma once

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <memory>

#include "config.h"
#include "pcm_ring_buffer.h"

namespace ptt {

// Manages the 4 MB PSRAM ring buffer and ES8311/M5.Mic capture on Core 1.
class HandsetAudio {
public:
    HandsetAudio() = default;
    ~HandsetAudio();

    bool begin();

    bool start_capture();
    void stop_capture();

    bool is_capturing() const { return capturing_.load(std::memory_order_acquire); }
    size_t consume_captured_bytes();

    PcmRingBuffer* ring_buffer() { return ring_.get(); }

private:
    static void buffer_release_callback(void* args, void* data, size_t length);
    void on_buffer_released(int16_t* samples, size_t sample_count);
    bool queue_dma_buffer(int16_t* buffer, bool use_current_rate);

    uint8_t* psram_storage_ = nullptr;
    std::unique_ptr<PcmRingBuffer> ring_;
    int16_t dma_buffers_[2][config::kDmaChunkSamples] = {};

    std::atomic<bool> capturing_{false};
    std::atomic<int> in_flight_{0};
    std::atomic<size_t> captured_bytes_delta_{0};
};

} // namespace ptt
