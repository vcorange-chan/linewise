// Component diagnostic only. The actual immutable adapter TU is supplied by
// the source-bound builder; the production library is never edited or replaced.
#include <iostream>
#include <unistd.h>
#ifndef LINEWISE_ADAPTER_TU
#error "Explicit exact adapter translation unit required"
#endif
#include LINEWISE_ADAPTER_TU

namespace {
std::atomic<int> probe_full_calls{0};
const char *exception_code(const std::exception &error) {
    const std::string message = error.what();
    if (message == "ASR returned invalid segment evidence") return "invalid_segment_evidence";
    if (message == "Local ASR inference failed") return "inference_failed";
    if (message == "Local ASR cancelled") return "cancelled";
    if (message == "Local model could not be loaded") return "model_load_failed";
    if (message == "ASR session window mismatch") return "session_window_mismatch";
    if (message == "PCM close unconfirmed") return "pcm_close_unconfirmed";
    return "unclassified_exception";
}
}

extern "C" int __real_whisper_full(whisper_context *, whisper_full_params, const float *, int);

// This observer forwards every parameter and callback pointer unchanged and
// calls the real engine exactly once. It never changes model/context/token state.
extern "C" int __wrap_whisper_full(whisper_context *context, whisper_full_params parameters,
                                    const float *samples, int sample_count) {
    ++probe_full_calls;
    std::cout << "{\"event\":\"engine_call\",\"sample_count\":" << sample_count
        << ",\"threads\":" << parameters.n_threads
        << ",\"strategy\":" << static_cast<int>(parameters.strategy)
        << ",\"no_context\":" << (parameters.no_context ? "true" : "false")
        << ",\"token_timestamps\":" << (parameters.token_timestamps ? "true" : "false")
        << ",\"split_on_word\":" << (parameters.split_on_word ? "true" : "false")
        << ",\"translate\":" << (parameters.translate ? "true" : "false")
        << ",\"abort_callback_present\":" << (parameters.abort_callback ? "true" : "false")
        << ",\"abort_user_data_present\":" << (parameters.abort_callback_user_data ? "true" : "false")
        << ",\"language_en\":" << (parameters.language && std::string(parameters.language) == "en" ? "true" : "false")
        << "}" << std::endl;
    const int status = __real_whisper_full(context, parameters, samples, sample_count);
    std::cout << "{\"event\":\"engine_return\",\"status\":" << status
        << "}" << std::endl;
    if (status != 0) return status;
    const int segment_count = whisper_full_n_segments(context);
    for (int i = 0; i < segment_count && i < 4096; ++i) {
        const char *raw = whisper_full_get_segment_text(context, i);
        const std::string text = raw ? raw : "";
        // Text is examined only for length/empty/UTF8 flags. No text or token IDs
        // are written, including on an exception or invalid segment boundary.
        std::cout << "{\"event\":\"engine_segment\",\"index\":" << i
            << ",\"t0_10ms\":" << whisper_full_get_segment_t0(context, i)
            << ",\"t1_10ms\":" << whisper_full_get_segment_t1(context, i)
            << ",\"text_bytes\":" << text.size()
            << ",\"text_empty\":" << (text.empty() ? "true" : "false")
            << ",\"text_valid_utf8\":" << (valid_utf8(text) ? "true" : "false")
            << ",\"token_count\":" << whisper_full_n_tokens(context, i)
            << "}" << std::endl;
    }
    return status;
}

int main(int argc, char **argv) {
    if (argc != 3) return 64;
    std::cout << "{\"event\":\"probe_start\",\"pid\":" << getpid()
        << ",\"uid\":" << getuid() << ",\"original_window_index\":94"
        << ",\"original_start_frame\":45120000,\"original_end_frame\":45600000"
        << ",\"clip_start_frame\":0,\"clip_end_frame\":480000,\"fresh_context\":true}"
        << std::endl;
    // Host verifies this exact executable/PID incarnation before enabling the
    // single inference. Closing stdin without RUN starts no model operation.
    std::string admission;
    if (!std::getline(std::cin, admission) || admission != "RUN") return 65;
    // Same logger setup as the JNI session-open boundary: it discards arbitrary
    // upstream log strings; paths, captions and model messages are not printed.
    std::call_once(logger_once, [] { whisper_log_set(capture_allocation, nullptr); });
    bool succeeded = false, close_returned = false;
    const char *code = "none";
    size_t response_bytes = 0;
    try {
        open_chunk_session(1, argv[1], argv[2], "en", 4, 16000, 1, 480000, 0);
        const auto response = next_chunk_session(1, 0, 480000);
        response_bytes = response.size();
        succeeded = true;
    } catch (const std::exception &error) {
        code = exception_code(error);
    } catch (...) {
        code = "non_standard_exception";
    }
    try { close_chunk_session(1); close_returned = true; }
    catch (...) { close_returned = false; }
    std::cout << "{\"event\":\"probe_result\",\"success\":" << (succeeded ? "true" : "false")
        << ",\"code\":" << quote(code) << ",\"response_bytes\":" << response_bytes
        << ",\"full_calls\":" << probe_full_calls.load()
        << ",\"close_returned\":" << (close_returned ? "true" : "false")
        << ",\"registry_empty\":" << (sessions.empty() ? "true" : "false") << "}" << std::endl;
    return close_returned ? (succeeded ? 0 : 2) : 3;
}
