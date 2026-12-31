#include "audio.h"

#include <M5Unified.h>
#include <esp_heap_caps.h>
#include <freertos/FreeRTOS.h>
#include <freertos/task.h>

namespace ptt {

namespace {

constexpr uint8_t kAudioCore = 1;
constexpr uint8_t kEs8311Address = 0x18;

// M5Unified's StickS3 speaker-off callback only drops the PA enable, leaving the ES8311
// analog block, DAC and headphone driver powered between Chirps. Power the codec fully
// down (same end state as M5Unified's mic-off sequence); speaker/mic begin re-enable it.
void power_down_es8311() {
    static constexpr uint8_t kSequence[][2] = {
        {0x12, 0x02}, // DAC power down
        {0x13, 0x00}, // headphone driver off
        {0x0D, 0xFC}, // analog circuitry power down
        {0x0E, 0x6A}, // PGA / ADC modulator off
        {0x00, 0x00}, // CSM power down
    };
    for (const auto& reg : kSequence) {
        M5.In_I2C.writeRegister8(kEs8311Address, reg[0], reg[1], 100000);
    }
}

} // namespace

bool HandsetAudio::M5CodecAdapter::is_mic_running() const {
    return M5.Mic.isRunning();
}

bool HandsetAudio::M5CodecAdapter::is_mic_recording() const {
    return M5.Mic.isRecording() > 0;
}

bool HandsetAudio::M5CodecAdapter::mic_begin() {
    auto mic_cfg = M5.Mic.config();
    mic_cfg.sample_rate = config::kSampleRateHz;
    mic_cfg.stereo = false;
    mic_cfg.task_pinned_core = kAudioCore;
    M5.Mic.config(mic_cfg);
    M5.Mic.setBufferReleaseCallback(&owner_, &HandsetAudio::buffer_release_callback);
    return M5.Mic.begin();
}

void HandsetAudio::M5CodecAdapter::mic_end() {
    M5.Mic.end();
}

bool HandsetAudio::M5CodecAdapter::is_speaker_running() const {
    return M5.Speaker.isRunning();
}

bool HandsetAudio::M5CodecAdapter::is_speaker_playing() const {
    return M5.Speaker.isPlaying();
}

bool HandsetAudio::M5CodecAdapter::speaker_begin() {
    auto spk_cfg = M5.Speaker.config();
    spk_cfg.task_pinned_core = kAudioCore;
    // Small I2S TX ring (~10.7 ms at 48 kHz) keeps Start-Chirp switch under 50 ms.
    spk_cfg.dma_buf_count = 4;
    spk_cfg.dma_buf_len = 128;
    M5.Speaker.config(spk_cfg);
    return M5.Speaker.begin();
}

void HandsetAudio::M5CodecAdapter::speaker_set_volume(uint8_t volume) {
    M5.Speaker.setVolume(volume);
}

void HandsetAudio::M5CodecAdapter::speaker_tone(uint16_t frequency_hz, uint16_t duration_ms) {
    M5.Speaker.tone(static_cast<float>(frequency_hz), duration_ms);
}

void HandsetAudio::M5CodecAdapter::speaker_end() {
    M5.Speaker.end();
    power_down_es8311();
}

void HandsetAudio::M5CodecAdapter::delay_ms(uint16_t ms) {
    const TickType_t ticks = pdMS_TO_TICKS(ms);
    vTaskDelay(ticks > 0 ? ticks : 1);
}

HandsetAudio::HandsetAudio()
    : codec_(*this), arbiter_(codec_, kDefaultChirpVolume) {}

HandsetAudio::~HandsetAudio() {
    stop_capture();
    arbiter_.ensure_idle();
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
        Serial.println("[audio] Failed to allocate 4 MiB PSRAM ring buffer");
        return false;
    }
    ring_ = std::make_unique<PcmRingBuffer>(psram_storage_, config::kPsramRingBufferBytes);

    // Leave both Speaker (AW8737 PA) and Mic powered down at idle.
    arbiter_.ensure_idle();

    // Verify Mic codec initializes cleanly, then return to idle half-duplex state.
    if (!arbiter_.enter_mic_mode()) {
        Serial.println("[audio] M5.Mic.begin() failed");
        return false;
    }
    arbiter_.ensure_idle();

    Serial.printf("[audio] Ready (4 MiB PSRAM @ %p, %u Hz mono, half-duplex core %u, vol %u/%u)\n",
                  static_cast<void*>(psram_storage_),
                  static_cast<unsigned>(config::kSampleRateHz),
                  static_cast<unsigned>(kAudioCore),
                  static_cast<unsigned>(arbiter_.volume()),
                  static_cast<unsigned>(kMaxBatterySafeChirpVolume));
    return true;
}

bool HandsetAudio::start_capture(bool muted) {
    if (!ring_) {
        return false;
    }
    if (capturing_.load(std::memory_order_acquire)) {
        return true;
    }

    const uint32_t switch_start_ms = millis();
    if (!arbiter_.play_start_chirp_and_enter_mic(muted)) {
        Serial.println("[audio] Failed to enter Mic mode after Start-Chirp");
        return false;
    }

    captured_bytes_delta_.store(0, std::memory_order_relaxed);
    latest_vu_level_.store(0.0f, std::memory_order_release);
    rms_tracker_.reset();
    capturing_.store(true, std::memory_order_release);

    const bool first_ok = queue_dma_buffer(dma_buffers_[0], false);
    const bool second_ok = queue_dma_buffer(dma_buffers_[1], false);
    if (!first_ok && !second_ok) {
        capturing_.store(false, std::memory_order_release);
        arbiter_.exit_mic_mode();
        Serial.println("[audio] Failed to queue initial DMA buffers");
        return false;
    }

    Serial.printf("[audio] Capture started (switch=%u ms, muted=%d)\n",
                  static_cast<unsigned>(millis() - switch_start_ms),
                  muted ? 1 : 0);
    return true;
}

void HandsetAudio::stop_capture() {
    capturing_.store(false, std::memory_order_release);
    latest_vu_level_.store(0.0f, std::memory_order_release);

    // Wait for our in-flight DMA release callbacks so the final 20 ms lands in PSRAM
    // before arbiter_.exit_mic_mode() drains M5.Mic.isRecording() and calls M5.Mic.end().
    const TickType_t deadline = xTaskGetTickCount() + pdMS_TO_TICKS(250);
    while (in_flight_.load(std::memory_order_acquire) > 0 &&
           static_cast<int32_t>(xTaskGetTickCount() - deadline) < 0) {
        vTaskDelay(1);
    }

    if (rms_tracker_.sample_count() > 0) {
        const unsigned duration_ms = static_cast<unsigned>(
            (rms_tracker_.sample_count() * 1000U) / config::kSampleRateHz);
        Serial.printf("[audio] Session RMS=%.5f (samples=%u, duration=%u ms)\n",
                      static_cast<double>(rms_tracker_.rms()),
                      static_cast<unsigned>(rms_tracker_.sample_count()),
                      duration_ms);
    }

    arbiter_.exit_mic_mode();
}

void HandsetAudio::play_chirp(ChirpKind kind, bool muted) {
    if (capturing_.load(std::memory_order_acquire)) {
        stop_capture();
    }
    arbiter_.play_chirp(kind, muted);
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
        const float chunk_rms = rms_tracker_.add_samples(samples, sample_count);
        latest_vu_level_.store(vu_level_from_rms(chunk_rms),
                               std::memory_order_release);
    }

    if (capturing_.load(std::memory_order_acquire)) {
        // Re-queue immediately at current sample rate for continuous capture.
        queue_dma_buffer(samples, true);
    }

    in_flight_.fetch_sub(1, std::memory_order_acq_rel);
}

} // namespace ptt
