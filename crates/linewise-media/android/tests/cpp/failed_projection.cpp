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
// Token intervals are controlled engine evidence, never inferred from text.
struct Token { const char *text; int64_t start, end; };
std::vector<Token> tokens;
std::string token_text;
std::shared_ptr<std::atomic_bool> cancelled;
const char *text(int index) {
    if (!tokens.empty()) return token_text.c_str();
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
int whisper_full_n_tokens(whisper_context *, int) { return fixture::tokens.empty() ? 1 : static_cast<int>(fixture::tokens.size()); }
whisper_token_data whisper_full_get_token_data(whisper_context *, int, int index) {
    whisper_token_data value{}; value.id = 1; value.p = 0.9f;
    value.t0 = fixture::tokens.empty() ? 0 : fixture::tokens[index].start;
    value.t1 = fixture::tokens.empty() ? 10 : fixture::tokens[index].end;
    return value;
}
whisper_token whisper_token_eot(whisper_context *) { return 100; }
const char *whisper_full_get_token_text(whisper_context *, int, int index) { return fixture::tokens.empty() ? " hello" : fixture::tokens[index].text; }
}

#ifndef LINEWISE_EXPECT_LEGACY_WORDS
#define LINEWISE_PARTIAL_WORD_EVIDENCE_V2
#endif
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
        if (mode == 3) {
            // Cancellation still blocks a new inference after preserving the
            // completed diagnostic original.
            refuses([&] { value->next(480000, 496000); });
            require(fixture::calls == 1);
        } else {
            // A complete failed-projection original consumes its exact input
            // window. The caller persists it before asking for the next chunk.
            const auto next = value->next(480000, 496000);
            require(next.find("\"failed_projection\":{\"version\":1") != std::string::npos);
            require(fixture::calls == 2);
        }
        value->close(); require(fixture::frees == 1); ++cases;
    }
    for (int mode : {4, 5}) {
        fixture::mode = mode;
        auto value = session(); value->load_model("controlled");
        refuses([&] { value->next(0, 480000); });
        refuses([&] { value->next(0, 480000); });
        require(fixture::calls == 1); value->close(); require(fixture::frees == 1); ++cases;
    }
    require(cases == 7);
    // A word may join subword tokens, but every meaningful subword must have
    // positive original time evidence. Punctuation adds text, never a fabricated
    // interval; zero-width punctuation cannot replace valid lexical anchors.
    struct TokenCase { const char *name; std::vector<fixture::Token> tokens; bool publish; const char *text; };
    const std::vector<TokenCase> token_cases = {
        {"tokens-multitoken", {{" hel", 1, 3}, {"lo", 3, 5}}, true, " hello"},
        {"tokens-punctuation-at-end", {{" hel", 1, 3}, {"lo", 3, 5}, {".", 5, 5}}, true, " hello."},
        {"tokens-punctuation-zero-origin", {{" hel", 1, 3}, {"lo", 3, 5}, {".", 0, 0}}, true, " hello."},
        {"tokens-first-negative", {{" hel", -1, -1}, {"lo", 3, 5}}, false, " hello"},
        {"tokens-first-zero-width", {{" hel", 1, 1}, {"lo", 3, 5}}, false, " hello"},
        {"tokens-last-negative", {{" hel", 1, 3}, {"lo", -1, -1}}, false, " hello"},
        {"tokens-last-zero-width", {{" hel", 1, 3}, {"lo", 5, 5}}, false, " hello"},
    };
    int token_failures = 0;
    for (const auto &test : token_cases) {
        fixture::mode = 0; fixture::tokens = test.tokens; fixture::token_text = test.text;
        auto value = session(); value->load_model("controlled");
        const auto raw = value->next(0, 480000);
        save(std::string(test.name) + ".json", raw);
        const bool expected = test.publish
            ? raw.find(std::string("\"word\":") + quote(test.text) + ",\"start\":0.01,\"end\":0.05") != std::string::npos
                && raw.find("\"rejected_segments\":0") != std::string::npos
            : raw.find("\"words\":[]") != std::string::npos
                && raw.find("\"rejected_segments\":1") != std::string::npos;
        if (!expected) { ++token_failures; std::cerr << "TOKEN_WORD_CASE_FAILED " << test.name << '\n'; }
        require(raw.find(std::string("\"text\":") + quote(test.text)) != std::string::npos);
        value->close(); require(fixture::frees == 1 && fixture::calls == 1); ++cases;
    }
    fixture::tokens.clear(); fixture::token_text.clear();
    std::cout << "TOKEN_WORD_HOST_CASES cases=" << token_cases.size() << " failures=" << token_failures << " models_run=0\n";
    if (token_failures != 0) return 1;
#endif
    const std::vector<std::pair<int64_t, int64_t>> invalid_words = {{4, 4}, {-1, -1}, {5, 4}, {4, 20}};
    for (size_t index = 0; index < invalid_words.size(); ++index) {
        fixture::mode = 0;
        fixture::tokens = {{" left", 1, 3}, {" um", invalid_words[index].first, invalid_words[index].second}, {" right", 6, 8}};
        fixture::token_text = " left um right";
        auto value = session(); value->load_model("controlled");
        const auto raw = value->next(0, 480000);
        save("partial-words-" + std::to_string(index) + ".json", raw);
        require(raw.find("\"text\":\" left um right\"") != std::string::npos);
#if defined(LINEWISE_EXPECT_LEGACY_WORDS) || defined(LINEWISE_BASELINE)
        require(raw.find("\"words\":[]") != std::string::npos);
#else
        require(raw.find("\"word\":\" left\",\"start\":0.01,\"end\":0.03") != std::string::npos);
        require(raw.find("\"word\":\" right\",\"start\":0.06,\"end\":0.08") != std::string::npos);
        require(raw.find("\"word\":\" um\"") == std::string::npos);
#endif
        value->close(); require(fixture::frees == 1 && fixture::calls == 1); ++cases;
    }
    fixture::tokens.clear(); fixture::token_text.clear();
    std::cout << "PARTIAL_WORD_HOST_CASES cases=" << invalid_words.size() << " models_run=0\n";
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
