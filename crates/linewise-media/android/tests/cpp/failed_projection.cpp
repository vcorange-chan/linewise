// Host-only controlled dependencies around the actual production session header.
// Real adapter quote/UTF8 helpers are extracted unchanged by the verifier.
#include <whisper.h>
#include <algorithm>
#include <array>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <fstream>
#include <iomanip>
#include <iostream>
#include <locale>
#include <memory>
#include <sstream>
#include <stdexcept>
#include <string>
#include <vector>
#include LINEWISE_RESPONSE_HEADER
#include LINEWISE_QUOTE_UTF8_HEADER

struct whisper_context {};
struct rusage { long ru_maxrss = 777; };
constexpr int RUSAGE_SELF = 0;
int getrusage(int, rusage *) { return 0; }
uint64_t peak_rss_kb() { return 777; }
constexpr const char *decoder_init_overlay = "none";
struct Metric { const char *name; };
constexpr Metric allocation_metrics[] = {{"model"}};
using AllocationValues = std::array<double, 1>;
struct AllocationCapture { AllocationValues values{{-1}}; std::string json() const { return "{}"; } };
struct Word { std::string text; int64_t start = -1, end = -1; double probability = 0; int tokens = 0; };

struct Wave {
    uint32_t rate = 16000;
    uint16_t channels = 1;
    uint64_t frames = 496000;
    explicit Wave(const std::string &) {}
    void seek_frame(uint64_t) {}
    std::vector<float> read(uint64_t count, const std::atomic_bool &) { return std::vector<float>(count); }
    void close() {}
};
std::vector<float> resample(std::vector<float> input, uint32_t, const std::atomic_bool &) { return input; }

namespace fixture {
int mode = 0, calls = 0, frees = 0;
bool expected_independent = true;
std::shared_ptr<std::atomic_bool> cancelled;
const char *text(int index) {
    if (mode == 2 && index == 1) return "\xff\xc3";
    return index == 2 ? "after" : " hello";
}
}
extern "C" {
int whisper_lang_id(const char *) { return 0; }
whisper_context_params whisper_context_default_params() { return {}; }
whisper_context *whisper_init_from_file_with_params(const char *, whisper_context_params params) {
    if (params.use_gpu || params.flash_attn) return nullptr;
    return new whisper_context;
}
void whisper_free(whisper_context *context) { ++fixture::frees; delete context; }
whisper_full_params whisper_full_default_params(whisper_sampling_strategy) { return {}; }
int whisper_full(whisper_context *, whisper_full_params parameters, const float *, int) {
    ++fixture::calls;
    if (parameters.no_context != fixture::expected_independent || !parameters.token_timestamps || parameters.translate)
        return -3;
    if (fixture::mode == 3) fixture::cancelled->store(true); // After successful full, before projection.
    if (fixture::mode == 4) {
        fixture::cancelled->store(true);
        parameters.abort_callback(parameters.abort_callback_user_data);
    }
    return fixture::mode == 5 ? -9 : 0;
}
int whisper_full_n_segments(whisper_context *) { return fixture::mode == 0 || (fixture::mode == 6 && fixture::calls == 1) ? 1 : 3; }
const char *whisper_full_get_segment_text(whisper_context *, int index) { return fixture::text(index); }
int64_t whisper_full_get_segment_t0(whisper_context *, int index) { return index == 1 ? (fixture::mode == 2 ? 20 : 700) : (index == 2 ? -2 : 0); }
int64_t whisper_full_get_segment_t1(whisper_context *, int index) {
    return index == 1 ? (fixture::mode == 2 ? 30 : 700) : (index == 2 ? 9000 : 10);
}
int whisper_full_n_tokens(whisper_context *, int) { return 1; }
whisper_token_data whisper_full_get_token_data(whisper_context *, int, int) {
    whisper_token_data value{}; value.id = 1; value.t0 = 0; value.t1 = 10; value.p = 0.9f; return value;
}
whisper_token whisper_token_eot(whisper_context *) { return 100; }
const char *whisper_full_get_token_text(whisper_context *, int, int) { return " hello"; }
}

#include LINEWISE_SESSION_HEADER
#include LINEWISE_LEGACY_HEADER

void require(bool value) { if (!value) throw std::runtime_error("Projection invariant failed"); }
template <class F> void refuses(F action) {
    bool failed = false; try { action(); } catch (const std::exception &) { failed = true; }
    require(failed);
}
int main(int argc, char **argv) {
    if (argc != 2) return 64;
    int cases = 0;
    const std::string directory = argv[1];
    auto save = [&](const std::string &name, const std::string &bytes) {
        std::ofstream file(directory + "/" + name, std::ios::binary); file << bytes; require(file.good());
    };
    auto session = [&] {
        fixture::calls = 0; fixture::frees = 0;
        fixture::expected_independent = true;
        fixture::cancelled = std::make_shared<std::atomic_bool>(false);
        return std::make_unique<ChunkSession>("controlled", "en", 4, fixture::cancelled, 16000, 1, 496000, 0);
    };
    fixture::mode = 0;
    {
        auto value = session(); value->load_model("controlled");
        save("valid-first.json", value->next(0, 480000));
        save("valid-last.json", value->next(480000, 496000));
        require(fixture::calls == 2); value->close(); require(fixture::frees == 1); ++cases;
    }
#ifndef LINEWISE_BASELINE
    const auto codec = linewise::failed_projection_json({{0, -2, 9000, std::string("\0\xff", 2)}});
    require(codec == "{\"version\":1,\"code\":\"invalid_segment_evidence\",\"engine_segments\":[{\"index\":0,\"t0_10ms\":-2,\"t1_10ms\":9000,\"text_bytes_hex\":\"00ff\"}]}");
    save("codec.json", codec); ++cases;
    for (int mode : {1, 2, 3}) {
        fixture::mode = mode;
        auto value = session(); value->load_model("controlled");
        const auto raw = value->next(0, 480000);
        require(raw.find("\"segments\":") == std::string::npos);
        require(raw.find("\"failed_projection\":{\"version\":1") != std::string::npos);
        require(raw.find("\"t0_10ms\":-2,\"t1_10ms\":9000") != std::string::npos);
        require(raw.find(mode == 2 ? "ffc3" : "2068656c6c6f") != std::string::npos);
        if (mode == 3) require(raw.find("\"cancelled_after_completion\":true") != std::string::npos);
        save("failed-" + std::to_string(mode) + ".json", raw);
        refuses([&] { value->next(0, 480000); });
        refuses([&] { value->next(480000, 496000); });
        require(fixture::calls == 1); value->close(); require(fixture::frees == 1); ++cases;
    }
    for (int mode : {4, 5}) {
        fixture::mode = mode;
        auto value = session(); value->load_model("controlled");
        refuses([&] { value->next(0, 480000); });
        refuses([&] { value->next(0, 480000); });
        require(fixture::calls == 1); value->close(); require(fixture::frees == 1); ++cases;
    }
    require(cases == 7);
#endif
    for (int mode : {0, 6}) {
        fixture::mode = mode; fixture::calls = 0; fixture::frees = 0;
        fixture::expected_independent = false;
        fixture::cancelled = std::make_shared<std::atomic_bool>(false);
        const auto raw = transcribe("controlled", "controlled", "en", 4, fixture::cancelled);
        save(mode == 0 ? "legacy-valid.json" : "legacy-partial.json", raw);
        require(fixture::calls == 2 && fixture::frees == 1);
        if (mode == 6) require(raw.find("\"complete\":false") != std::string::npos);
        ++cases;
    }
    std::cout << "FAILED_PROJECTION_HOST_OK cases=" << cases << " models_run=0\n";
}
