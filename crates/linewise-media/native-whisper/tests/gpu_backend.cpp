#include "../gpu_backend.hpp"
#include <iostream>
#include <string>

using namespace linewise_whisper;
struct Parameters { bool use_gpu = false; int gpu_device = -1; bool flash_attn = true; };
void require(bool value) { if (!value) throw std::runtime_error("GPU contract failed"); }
template <class F> void refuses(F action) {
    bool rejected = false;
    try { action(); } catch (const std::runtime_error &) { rejected = true; }
    require(rejected);
}
int main() {
    int cases = 0;
    Parameters p;
    refuses([&] { configure_cuda_context(p, 0); }); require(!p.use_gpu); ++cases;
    refuses([&] { configure_cuda_context(p, -1); }); require(!p.use_gpu); ++cases;
    configure_cuda_context(p, 1); require(p.use_gpu && p.gpu_device == 0 && !p.flash_attn); ++cases;
    CudaInitializationEvidence e;
    refuses([&] { e.require_initialized(); }); ++cases;
    e.observe("whisper_backend_init_gpu: no GPU found\n");
    refuses([&] { e.require_initialized(); }); ++cases;
    e = {}; e.observe("whisper_backend_init_gpu: using CUDA0 backend\n"); e.require_initialized(); ++cases;
    e.observe("whisper_backend_init_gpu: failed to initialize CUDA0 backend\n");
    refuses([&] { e.require_initialized(); }); ++cases;
    e = {}; e.observe("whisper_backend_init_gpu: using Vulkan0 backend\n");
    refuses([&] { e.require_initialized(); }); ++cases;
    // CUDA exists at preflight, but Whisper returned a context without ever
    // selecting CUDA: the caller must reject it before its first inference.
    configure_cuda_context(p, 1); e = {};
    e.observe("whisper_backend_init: using CPU backend\n");
    refuses([&] { e.require_initialized(); }); ++cases;
    e.observe(nullptr); e.observe("private path or transcript is not evidence");
    require(!e.selected && !e.failed); ++cases;
    e = {}; e.observe("whisper_backend_init_gpu: no GPU found\n");
    e.observe("whisper_backend_init_gpu: using CUDA0 backend\n");
    refuses([&] { e.require_initialized(); }); ++cases;
    require(std::string(cuda_backend_policy) == "cuda-required-v1"); ++cases;
    std::cout << "{\"cases\":" << cases << ",\"failed\":0}\n";
}
