#pragma once

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <stdexcept>
#include <string>
#include <vector>

namespace linewise {
// Only a completed engine call can reach this projection-specific failure.
// Session callers preserve its returned evidence; legacy callers retain their
// existing std::exception failure/partial behavior.
struct SegmentProjectionFailure : std::runtime_error {
    SegmentProjectionFailure() : std::runtime_error("ASR returned invalid segment evidence") {}
};

struct EngineSegmentEvidence {
    int index;
    int64_t start_ticks, end_ticks;
    std::string text_bytes;
};

// A failed projection is not a subtitle. Hex is lossless even for invalid UTF8;
// raw signed engine ticks are never offset, clamped, stretched or discarded.
inline std::string failed_projection_json(const std::vector<EngineSegmentEvidence> &segments) {
    constexpr char digits[] = "0123456789abcdef";
    std::string result = "{\"version\":1,\"code\":\"invalid_segment_evidence\",\"engine_segments\":[";
    bool first = true;
    for (const auto &segment : segments) {
        if (!first) result += ',';
        first = false;
        result += "{\"index\":" + std::to_string(segment.index) +
            ",\"t0_10ms\":" + std::to_string(segment.start_ticks) +
            ",\"t1_10ms\":" + std::to_string(segment.end_ticks) + ",\"text_bytes_hex\":\"";
        for (unsigned char byte : segment.text_bytes) {
            result += digits[byte >> 4]; result += digits[byte & 15];
        }
        result += "\"}";
    }
    return result + "]}";
}

// A cancel request after inference returned is different from an abort actually
// observed by the engine. Only the latter invalidates the current chunk.
struct ChunkAbort {
    const std::atomic_bool &requested;
    std::atomic_bool observed{false};
    static bool poll(void *opaque) {
        auto &state = *static_cast<ChunkAbort *>(opaque);
        if (!state.requested.load()) return false;
        state.observed.store(true);
        return true;
    }
};

// Consumption policy belongs after evidence publication. JNI only guards its
// actual signed-array-length representation here, never a 16 MiB business cap.
inline int32_t byte_array_size(size_t bytes) {
    if (bytes > static_cast<size_t>(std::numeric_limits<int32_t>::max()))
        throw std::runtime_error("Local ASR response exceeds JNI array capacity");
    return static_cast<int32_t>(bytes);
}
} // namespace linewise
