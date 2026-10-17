#pragma once

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <stdexcept>

namespace linewise {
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
