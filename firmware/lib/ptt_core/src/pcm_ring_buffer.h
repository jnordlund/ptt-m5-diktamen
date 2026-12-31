#pragma once

#include <atomic>
#include <cstddef>
#include <cstdint>

namespace ptt {

// Lock-free single-producer / single-consumer (SPSC) byte ring buffer backed by
// caller-owned storage (4 MiB PSRAM on Handset).
class PcmRingBuffer {
public:
    PcmRingBuffer(uint8_t* storage, size_t capacity);

    size_t capacity() const { return capacity_; }
    size_t available() const;
    size_t free_space() const;

    // Producer (Core 1): appends up to len bytes, returning the number written.
    size_t write(const uint8_t* data, size_t len);

    // Consumer (Core 0): reads len bytes if available() >= len; otherwise reads 0.
    size_t read_exact(uint8_t* out, size_t len);

    // Consumer (Core 0): reads up to max_len available bytes (for final partial frame).
    size_t read_up_to(uint8_t* out, size_t max_len);

    // Copy without releasing storage. A reconnect can restart at offset zero.
    size_t peek(size_t offset, uint8_t* out, size_t max_len) const;

    // Consumer (Core 0) or quiescent reset: drops all currently buffered bytes.
    void discard();

private:
    size_t used_from(size_t read_idx, size_t write_idx) const;
    size_t advance_index(size_t idx, size_t delta) const;

    uint8_t* storage_;
    size_t capacity_;
    size_t span_;
    std::atomic<size_t> read_idx_{0};
    std::atomic<size_t> write_idx_{0};
};

} // namespace ptt
