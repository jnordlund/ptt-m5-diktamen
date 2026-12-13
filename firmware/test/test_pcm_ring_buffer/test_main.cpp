#include <unity.h>

#include <cstdint>
#include <vector>

#include "pcm_ring_buffer.h"

namespace {

void test_packs_two_20ms_chunks_into_one_40ms_frame() {
    std::vector<uint8_t> storage(4096, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());

    std::vector<uint8_t> chunk1(640);
    std::vector<uint8_t> chunk2(640);
    for (size_t i = 0; i < 640; ++i) {
        chunk1[i] = static_cast<uint8_t>(i & 0xFF);
        chunk2[i] = static_cast<uint8_t>((i + 17) & 0xFF);
    }

    TEST_ASSERT_EQUAL_UINT32(640, ring.write(chunk1.data(), chunk1.size()));
    TEST_ASSERT_EQUAL_UINT32(640, ring.available());

    std::vector<uint8_t> frame(1280, 0);
    // Not enough yet for a full 40 ms frame
    TEST_ASSERT_EQUAL_UINT32(0, ring.read_exact(frame.data(), frame.size()));
    TEST_ASSERT_EQUAL_UINT32(640, ring.available());

    TEST_ASSERT_EQUAL_UINT32(640, ring.write(chunk2.data(), chunk2.size()));
    TEST_ASSERT_EQUAL_UINT32(1280, ring.available());

    TEST_ASSERT_EQUAL_UINT32(1280, ring.read_exact(frame.data(), frame.size()));
    TEST_ASSERT_EQUAL_UINT32(0, ring.available());
    TEST_ASSERT_EQUAL_UINT8_ARRAY(chunk1.data(), frame.data(), 640);
    TEST_ASSERT_EQUAL_UINT8_ARRAY(chunk2.data(), frame.data() + 640, 640);
}

void test_wrap_around_preserves_byte_order() {
    std::vector<uint8_t> storage(16, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());

    const uint8_t first[12] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12};
    TEST_ASSERT_EQUAL_UINT32(12, ring.write(first, sizeof(first)));

    uint8_t out1[10] = {};
    TEST_ASSERT_EQUAL_UINT32(10, ring.read_exact(out1, sizeof(out1)));
    TEST_ASSERT_EQUAL_UINT8_ARRAY(first, out1, 10);

    // 2 bytes left ([11, 12]); write 14 more to fill completely across wrap boundary
    const uint8_t second[14] = {13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26};
    TEST_ASSERT_EQUAL_UINT32(14, ring.write(second, sizeof(second)));
    TEST_ASSERT_EQUAL_UINT32(16, ring.available());
    TEST_ASSERT_EQUAL_UINT32(0, ring.free_space());

    // Extra write when full returns 0 and leaves buffered bytes intact
    const uint8_t overflow[4] = {99, 98, 97, 96};
    TEST_ASSERT_EQUAL_UINT32(0, ring.write(overflow, sizeof(overflow)));

    uint8_t out2[16] = {};
    TEST_ASSERT_EQUAL_UINT32(16, ring.read_exact(out2, sizeof(out2)));
    const uint8_t expected[16] = {
        11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26};
    TEST_ASSERT_EQUAL_UINT8_ARRAY(expected, out2, 16);
    TEST_ASSERT_EQUAL_UINT32(0, ring.available());
}

void test_read_up_to_drains_final_partial_chunk_and_discard_clears_buffer() {
    std::vector<uint8_t> storage(2048, 0);
    ptt::PcmRingBuffer ring(storage.data(), storage.size());

    const uint8_t tail[5] = {42, 43, 44, 45, 46};
    TEST_ASSERT_EQUAL_UINT32(5, ring.write(tail, sizeof(tail)));

    uint8_t out[1280] = {};
    TEST_ASSERT_EQUAL_UINT32(5, ring.read_up_to(out, sizeof(out)));
    TEST_ASSERT_EQUAL_UINT8_ARRAY(tail, out, 5);
    TEST_ASSERT_EQUAL_UINT32(0, ring.available());

    TEST_ASSERT_EQUAL_UINT32(5, ring.write(tail, sizeof(tail)));
    ring.discard();
    TEST_ASSERT_EQUAL_UINT32(0, ring.available());
    TEST_ASSERT_EQUAL_UINT32(2048, ring.free_space());
}

} // namespace

int main() {
    UNITY_BEGIN();
    RUN_TEST(test_packs_two_20ms_chunks_into_one_40ms_frame);
    RUN_TEST(test_wrap_around_preserves_byte_order);
    RUN_TEST(test_read_up_to_drains_final_partial_chunk_and_discard_clears_buffer);
    return UNITY_END();
}
