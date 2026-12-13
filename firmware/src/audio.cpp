#include "audio.h"

#include <M5Unified.h>
#include <esp_heap_caps.h>
#include <freertos/FreeRTOS.h>
#include <freertos/task.h>

namespace ptt {

namespace {

constexpr uint8_t kAudioCore = 1;

} // namespace

HandsetAudio::~HandsetAudio() {
    stop_capture();
    if (M5.Mic.isRunning()) {
        M5.Mic.end();
    }
    M5.Mic.setBufferReleaseCallback(nullptr, nullptr);
    ring_.reset();
    if (psram_storage_ != nullptr) {
        heap_caps_free(psram_storage_);
        psram_storage_ = nullptr;
    }
}

bool HandsetAudio::begin() {
    psram_storage_ = static_cast<uint8_t*>(
        heap_caps_malloc(config::kPsramRingBufferBytes, MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT));
    if (psram_storage_ == nullptr) {
        Serial.println("[audio] Failed to allocate 4 MB PSRAM ring buffer");
        return false;
    }
    ring_ = std::make_unique<PcmRingBuffer>(psram_storage_, config::kPsramRingBufferBytes);

    // ES8311 half-duplex: power down Speaker & AW8737 PA before enabling Mic.
    if (M5.Speaker.isEnabled()) {
        while (M5.Speaker.isPlaying()) {
            vTaskDelay(1);
        }
        M5.Speaker.end();
    }

    auto mic_cfg = M5.Mic.config();
    mic_cfg.sample_rate = config::kSampleRateHz;
    mic_cfg.stereo = false;
    mic_cfg.task_pinned_core = kAudioCore; // Keep audio capture exclusively on Core 1.
    M5.Mic.config(mic_cfg);

    M5.Mic.setBufferReleaseCallback(this, &HandsetAudio::buffer_release_callback);

    if (!M5.Mic.begin()) {
        Serial.println("[audio] M5.Mic.begin() failed");
        return false;
    }

    Serial.printf("[audio] Ready (4 MB PSRAM @ %p, %u Hz mono, core %u)\n",
                  static_cast<void*>(psram_storage_),
                  static_cast<unsigned>(config::kSampleRateHz),
                  static_cast<unsigned>(kAudioCore));
    return true;
}

bool HandsetAudio::start_capture() {
    if (!ring_ || !M5.Mic.isRunning()) {
        return false;
    }
    if (capturing_.load(std::memory_order_acquire)) {
        return true;
    }

    captured_bytes_delta_.store(0, std::memory_order_relaxed);
    capturing_.store(true, std::memory_order_release);

    const bool first_ok = queue_dma_buffer(dma_buffers_[0], false);
    const bool second_ok = queue_dma_buffer(dma_buffers_[1], false);
    if (!first_ok && !second_ok) {
        capturing_.store(false, std::memory_order_release);
        Serial.println("[audio] Failed to queue initial DMA buffers");
        return false;
    }
    return true;
}

void HandsetAudio::stop_capture() {
    capturing_.store(false, std::memory_order_release);

    // Wait for in-flight DMA buffers (at most ~40 ms) to finish their release callback
    // so the final 20 ms of speech lands in the ring buffer before stop is sent.
    const TickType_t deadline = xTaskGetTickCount() + pdMS_TO_TICKS(250);
    while ((in_flight_.load(std::memory_order_acquire) > 0 || M5.Mic.isRecording() > 0) &&
           static_cast<int32_t>(xTaskGetTickCount() - deadline) < 0) {
        vTaskDelay(1);
    }
}

size_t HandsetAudio::consume_captured_bytes() {
    return captured_bytes_delta_.exchange(0, std::memory_order_acq_rel);
}

bool HandsetAudio::queue_dma_buffer(int16_t* buffer, bool use_current_rate) {
    in_flight_.fetch_add(1, std::memory_order_acq_rel);
    const bool queued = use_current_rate
        ? M5.Mic.record(buffer, config::kDmaChunkSamples)
        : M5.Mic.record(buffer, config::kDmaChunkSamples, config::kSampleRateHz, false);
    if (!queued) {
        in_flight_.fetch_sub(1, std::memory_order_acq_rel);
        return false;
    }
    return true;
}

void HandsetAudio::buffer_release_callback(void* args, void* data, size_t length) {
    auto* self = static_cast<HandsetAudio*>(args);
    if (self != nullptr && data != nullptr) {
        self->on_buffer_released(static_cast<int16_t*>(data), length);
    }
}

void HandsetAudio::on_buffer_released(int16_t* samples, size_t sample_count) {
    if (ring_ != nullptr && sample_count > 0) {
        const size_t bytes = sample_count * config::kBytesPerSample;
        const size_t written = ring_->write(reinterpret_cast<const uint8_t*>(samples), bytes);
        captured_bytes_delta_.fetch_add(written, std::memory_order_acq_rel);
    }

    if (capturing_.load(std::memory_order_acquire)) {
        // Re-queue immediately at current sample rate for continuous capture.
        queue_dma_buffer(samples, true);
    }

    in_flight_.fetch_sub(1, std::memory_order_acq_rel);
}

} // namespace ptt
