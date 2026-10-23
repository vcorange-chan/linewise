// Execute the real adapter translation unit, using the pinned public Whisper
// ABI and deterministic engine results. No model or inference is used.
#include "../../src/main/cpp/local_whisper.cpp"
#include <iostream>
#include <new>

struct whisper_context {};
namespace fixture {
struct Scenario {
    int cancel_after_full = 0;
    int cancel_during_extract = 0;
    int abort_on = 0;
    int fail_on = 0;
    int invalid_on = 0;
    int zero_middle_on = 0, invalid_utf8_on = 0, negative_segment_on = 0;
    int fail_projection_capture_on = 0;
    bool abort_returns_zero = false;
    int word_start = 0, word_end = 10, token_count = 1;
    bool text_mismatch = false, model_failure = false;
};
Scenario scenario;
std::shared_ptr<std::atomic_bool> cancelled;
int calls = 0;
int freed = 0;
int loaded = 0, sample_count = 0, segment_count_reads = 0;
float first_sample = 0;
bool independent = false;
void reset(Scenario value) { scenario = value; calls = 0; freed = 0; loaded = 0; cancelled = std::make_shared<std::atomic_bool>(false); }
}

extern "C" {
int whisper_lang_id(const char *) { return 0; }
whisper_context_params whisper_context_default_params() { return {}; }
whisper_context *whisper_init_from_file_with_params(const char *, whisper_context_params) { ++fixture::loaded; return fixture::scenario.model_failure ? nullptr : new whisper_context; }
void whisper_free(whisper_context *context) { ++fixture::freed; delete context; }
whisper_full_params whisper_full_default_params(whisper_sampling_strategy) { return {}; }
void whisper_log_set(ggml_log_callback, void *) {}
int whisper_full(whisper_context *, whisper_full_params parameters, const float *samples, int count) {
    ++fixture::calls; fixture::segment_count_reads = 0;
    fixture::sample_count = count; fixture::first_sample = samples[0]; fixture::independent = parameters.no_context;
    if (fixture::scenario.abort_on == fixture::calls) {
        fixture::cancelled->store(true);
        if (!parameters.abort_callback(parameters.abort_callback_user_data)) throw std::runtime_error("Fixture abort was not observed");
        return fixture::scenario.abort_returns_zero ? 0 : -9;
    }
    if (fixture::scenario.cancel_after_full == fixture::calls) fixture::cancelled->store(true);
    return fixture::scenario.fail_on == fixture::calls ? -9 : 0;
}
int whisper_full_n_segments(whisper_context *) {
    ++fixture::segment_count_reads;
    if (fixture::scenario.fail_projection_capture_on == fixture::calls && fixture::segment_count_reads == 3)
        throw std::bad_alloc(); // First read after the middle segment failed projection.
    if (fixture::scenario.zero_middle_on == fixture::calls) return 3;
    return fixture::scenario.invalid_on == fixture::calls || fixture::scenario.invalid_utf8_on == fixture::calls ||
        fixture::scenario.negative_segment_on == fixture::calls ? 2 : 1;
}
const char *whisper_full_get_segment_text(whisper_context *, int index) {
    if (fixture::scenario.invalid_utf8_on == fixture::calls && index == 1) return "\xC3\x28";
    return fixture::scenario.token_count == 2 ? " hello hello" : " hello";
}
int64_t whisper_full_get_segment_t0(whisper_context *, int index) {
    if (fixture::scenario.negative_segment_on == fixture::calls && index == 1) return -1;
    return fixture::scenario.zero_middle_on == fixture::calls ? index * 10 : 0;
}
int64_t whisper_full_get_segment_t1(whisper_context *, int index) {
    if (fixture::scenario.zero_middle_on == fixture::calls) return index == 1 ? 10 : (index + 1) * 10;
    return fixture::scenario.invalid_on == fixture::calls && index == 1 ? 0 : 10;
}
int whisper_full_n_tokens(whisper_context *, int) { return fixture::scenario.token_count; }
whisper_token_data whisper_full_get_token_data(whisper_context *, int, int) {
    whisper_token_data value{}; value.id = 1; value.t0 = fixture::scenario.word_start; value.t1 = fixture::scenario.word_end; value.p = 0.9f; return value;
}
whisper_token whisper_token_eot(whisper_context *) { return 100; }
const char *whisper_full_get_token_text(whisper_context *, int, int) {
    if (fixture::scenario.cancel_during_extract == fixture::calls) fixture::cancelled->store(true);
    return fixture::scenario.text_mismatch ? " wrong" : " hello";
}
}

int main(int argc, char **argv) {
    if (argc != 4) return 2;
    try {
        const std::string one = argv[1], two = argv[2], output = argv[3];
        auto run = [&](const char *name, const std::string &wave, fixture::Scenario scenario) {
            fixture::reset(scenario);
            const auto raw = transcribe("explicit-fake-model", wave, "en", 1, fixture::cancelled);
            if (fixture::freed != 1) throw std::runtime_error("Context was not released before return");
            std::ofstream file(output + "/" + name + ".json", std::ios::binary); file << raw;
            if (!file) throw std::runtime_error("Fixture output failed");
        };
        fixture::Scenario config;
        config.cancel_after_full = 1; run("last_chunk_late_cancel", one, config);
        config = {}; config.cancel_during_extract = 1; run("cancel_during_last_extract", one, config);
        config = {}; config.cancel_after_full = 1; run("prefix_cancel", two, config);
        config = {}; config.abort_on = 2; run("prefix_engine_abort", two, config);
        config = {}; config.abort_on = 2; config.abort_returns_zero = true; run("prefix_zero_return_abort", two, config);
        config = {}; config.fail_on = 2; run("prefix_engine_failure", two, config);
        config = {}; config.invalid_on = 2; run("prefix_invalid_later_segment", two, config);
        run("complete_two_chunks", two, {});
        config = {}; config.cancel_after_full = 2; run("last_chunk_late_cancel_two", two, config);
        fixture::reset({}); fixture::cancelled->store(true);
        bool refused = false;
        try { (void)transcribe("explicit-fake-model", one, "en", 1, fixture::cancelled); }
        catch (const std::exception &) { refused = true; }
        if (!refused || fixture::calls != 0 || fixture::freed != 1) throw std::runtime_error("Precancel started inference");
        fixture::reset({}); fixture::scenario.abort_on = 1; fixture::scenario.abort_returns_zero = true;
        refused = false;
        try { (void)transcribe("explicit-fake-model", one, "en", 1, fixture::cancelled); }
        catch (const std::exception &) { refused = true; }
        if (!refused || fixture::freed != 1) throw std::runtime_error("Aborted first chunk became complete");
        if (linewise::byte_array_size(17 * 1024 * 1024) != 17 * 1024 * 1024 ||
            linewise::byte_array_size(2147483647ULL) != 2147483647) throw std::runtime_error("Evidence discarded at consumption limit");
        refused = false;
        try { (void)linewise::byte_array_size(2147483648ULL); } catch (const std::exception &) { refused = true; }
        if (!refused) throw std::runtime_error("JNI length overflow accepted");
        std::cout << "NATIVE_CHUNK_RESPONSE_OK cases=13 models_run=0\n";
        return 0;
    } catch (const std::exception &error) { std::cerr << "NATIVE_CHUNK_RESPONSE_FAILED " << error.what() << '\n'; return 1; }
}
