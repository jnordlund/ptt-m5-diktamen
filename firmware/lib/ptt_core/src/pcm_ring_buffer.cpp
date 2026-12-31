#include "pcm_ring_buffer.h"

#include <algorithm>
#include <cstring>

namespace ptt {

PcmRingBuffer::PcmRingBuffer(uint8_t* storage, size_t capacity)
    : storage_(storage),
      capacity_(storage != nullptr ? capacity : 0),
      span_(capacity_ * 2) {}

size_t PcmRingBuffer::used_from(size_t read_idx, size_t write_idx) const {
    if (write_idx >= read_idx) {
        return write_idx - read_idx;
    }
    return span_ - read_idx + write_idx;
}

size_t PcmRingBuffer::advance_index(size_t idx, size_t delta) const {
    if (span_ == 0) {
        return 0;
    }
    const size_t next = idx + delta;
    return (next >= span_) ? (next - span_) : next;
}

size_t PcmRingBuffer::available() const {
    const size_t r = read_idx_.load(std::memory_order_acquire);
    const size_t w = write_idx_.load(std::memory_order_acquire);
    return used_from(r, w);
}

size_t PcmRingBuffer::free_space() const {
    return capacity_ - available();
}

size_t PcmRingBuffer::write(const uint8_t* data, size_t len) {
    if (capacity_ == 0 || data == nullptr || len == 0) {
        return 0;
    }

    const size_t r = read_idx_.load(std::memory_order_acquire);
    const size_t w = write_idx_.load(std::memory_order_relaxed);
    const size_t free_bytes = capacity_ - used_from(r, w);
    const size_t to_write = std::min(len, free_bytes);
    if (to_write == 0) {
        return 0;
    }

    const size_t offset = (w >= capacity_) ? (w - capacity_) : w;
    const size_t first_part = std::min(to_write, capacity_ - offset);
    std::memcpy(storage_ + offset, data, first_part);
    const size_t second_part = to_write - first_part;
    if (second_part > 0) {
        std::memcpy(storage_, data + first_part, second_part);
    }

    write_idx_.store(advance_index(w, to_write), std::memory_order_release);
    return to_write;
}

size_t PcmRingBuffer::read_exact(uint8_t* out, size_t len) {
    if (capacity_ == 0 || out == nullptr || len == 0) {
        return 0;
    }
    if (available() < len) {
        return 0;
    }
    return read_up_to(out, len);
}

size_t PcmRingBuffer::read_up_to(uint8_t* out, size_t max_len) {
    const size_t n = peek(0, out, max_len);
    if (n > 0) {
        const size_t r = read_idx_.load(std::memory_order_relaxed);
        read_idx_.store(advance_index(r, n), std::memory_order_release);
    }
    return n;
}

size_t PcmRingBuffer::peek(size_t skip, uint8_t* out, size_t max_len) const {
    const size_t avail = available();
    if (skip >= avail || out == nullptr || max_len == 0) {
        return 0;
    }
    const size_t to_read = std::min(max_len, avail - skip);
    const size_t r = advance_index(read_idx_.load(std::memory_order_relaxed), skip);
    const size_t offset = (r >= capacity_) ? (r - capacity_) : r;
    const size_t first_part = std::min(to_read, capacity_ - offset);
    std::memcpy(out, storage_ + offset, first_part);
    const size_t second_part = to_read - first_part;
    if (second_part > 0) {
        std::memcpy(out + first_part, storage_, second_part);
    }

    return to_read;
}

void PcmRingBuffer::discard() {
    const size_t w = write_idx_.load(std::memory_order_acquire);
    read_idx_.store(w, std::memory_order_release);
}

} // namespace ptt
