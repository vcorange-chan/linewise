#pragma once
#include <cstring>
#include <stdexcept>

namespace linewise_whisper {
constexpr const char *cuda_backend_policy = "cuda-required-v1";

// Exact fixed events from the pinned whisper.cpp implementation. Raw engine
// messages, device names, paths and transcript text are never retained.
struct CudaInitializationEvidence {
    bool selected = false;
    bool failed = false;
    void observe(const char *message) noexcept {
        if (!message) return;
        if (std::strcmp(message, "whisper_backend_init_gpu: using CUDA0 backend\n") == 0) selected = true;
        if (std::strcmp(message, "whisper_backend_init_gpu: no GPU found\n") == 0 ||
            std::strcmp(message, "whisper_backend_init_gpu: failed to initialize CUDA0 backend\n") == 0) failed = true;
    }
    void require_initialized() const {
        if (!selected || failed) throw std::runtime_error("Local CUDA initialization unconfirmed");
    }
};

template <class Parameters>
void configure_cuda_context(Parameters &parameters, int cuda_device_count) {
    if (cuda_device_count <= 0) throw std::runtime_error("Local CUDA GPU unavailable");
    parameters.use_gpu = true;
    parameters.gpu_device = 0;
    parameters.flash_attn = false;
}
} // namespace linewise_whisper
