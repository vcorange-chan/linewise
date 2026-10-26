#pragma once
// Included after the adapter's Wave/Word/resample helpers, inside its private
// namespace. Legacy whole-task and bounded-session calls share this one codec.
struct WordEvidenceDiagnostics {
    uint64_t candidates = 0, rejected_segments = 0, overlaps = 0, invalid_intervals = 0;
    uint64_t out_of_bounds = 0, invalid_probabilities = 0, invalid_utf8_words = 0, text_mismatches = 0;
    const char *first_failure = nullptr;
    int first_segment = -1;
    bool has_range = false;
    int64_t minimum_start = 0, maximum_end = 0;
    void reject(const char *code, int segment) {
        if (!first_failure) { first_failure = code; first_segment = segment; }
    }
    std::string json() const {
        return "{\"candidate_words\":" + std::to_string(candidates) +
            ",\"rejected_segments\":" + std::to_string(rejected_segments) +
            ",\"overlaps\":" + std::to_string(overlaps) +
            ",\"invalid_intervals\":" + std::to_string(invalid_intervals) +
            ",\"out_of_bounds\":" + std::to_string(out_of_bounds) +
            ",\"invalid_probabilities\":" + std::to_string(invalid_probabilities) +
            ",\"invalid_utf8_words\":" + std::to_string(invalid_utf8_words) +
            ",\"text_mismatches\":" + std::to_string(text_mismatches) +
            ",\"first_failure_code\":" + (first_failure ? quote(first_failure) : "null") +
            ",\"first_failure_segment\":" + (first_failure ? std::to_string(first_segment) : "null") +
            ",\"minimum_start_ms\":" + (has_range ? std::to_string(minimum_start) : "null") +
            ",\"maximum_end_ms\":" + (has_range ? std::to_string(maximum_end) : "null") + "}";
    }
};

struct ChunkOutput { std::string segments; WordEvidenceDiagnostics evidence; };

std::string session_allocation_json(const AllocationValues &values) {
    std::ostringstream result; result.imbue(std::locale::classic()); result << '{';
    bool first = true;
    for (size_t index = 0; index < values.size(); ++index) if (values[index] >= 0) {
        if (!first) result << ',';
        first = false;
        result << '"' << allocation_metrics[index].name << "\":" << values[index];
    }
    result << '}'; return result.str();
}

ChunkOutput infer_chunk(whisper_context *context, Wave &wave, uint64_t frames,
                       const std::string &language, int threads,
                       const std::atomic_bool &cancelled, int64_t offset_ms,
                       bool independent_context) {
#if defined(LINEWISE_WINDOWS_CUDA_REQUIRED) || defined(LINEWISE_PARTIAL_WORD_EVIDENCE_V2)
    constexpr bool partial_word_evidence = true;
#else
    // Android's existing recipe stays byte-compatible until it explicitly
    // versions its native session protocol. Cloud adapters are independent.
    constexpr bool partial_word_evidence = false;
#endif
    auto samples = resample(wave.read(frames, cancelled), wave.rate, cancelled);
    auto parameters = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
    parameters.language = language.c_str(); parameters.n_threads = std::clamp(threads, 1, 4);
    parameters.print_realtime = false; parameters.print_progress = false;
    parameters.print_timestamps = false; parameters.print_special = false;
    parameters.token_timestamps = true; parameters.split_on_word = true; parameters.translate = false;
    if (independent_context) parameters.no_context = true;
    linewise::ChunkAbort abort{cancelled};
    parameters.abort_callback = linewise::ChunkAbort::poll; parameters.abort_callback_user_data = &abort;
    const int status = whisper_full(context, parameters, samples.data(), static_cast<int>(samples.size()));
    if (status != 0 || abort.observed.load())
        throw std::runtime_error(cancelled.load() ? "Local ASR cancelled" : "Local ASR inference failed");
    // Only a complete, validated current chunk is returned. Late cancellation
    // cannot discard a successful last inference or create a completed prefix.
    ChunkOutput output;
    auto &diagnostic = output.evidence;
    std::ostringstream chunk; chunk.imbue(std::locale::classic()); chunk << std::setprecision(9);
    bool first_segment = true;
    const int64_t duration_ms = static_cast<int64_t>(frames * 1000 / wave.rate);
    for (int index = 0; index < whisper_full_n_segments(context); ++index) {
        const std::string text = whisper_full_get_segment_text(context, index);
        const int64_t start = whisper_full_get_segment_t0(context, index) * 10;
        const int64_t end = std::min<int64_t>(whisper_full_get_segment_t1(context, index) * 10, duration_ms);
        if (text.empty()) continue;
        if (start < 0 || end <= start || !valid_utf8(text)) throw linewise::SegmentProjectionFailure();
        std::vector<Word> words; std::vector<bool> usable; Word current;
        bool current_usable = true, evidence = true;
        auto finish_word = [&]() { if (!current.text.empty()) {
            words.push_back(current); usable.push_back(current_usable);
            current = Word{}; current_usable = true;
        } };
        for (int token = 0; token < whisper_full_n_tokens(context, index); ++token) {
            const auto data = whisper_full_get_token_data(context, index, token);
            if (data.id >= whisper_token_eot(context)) continue;
            const std::string piece = whisper_full_get_token_text(context, index, token);
            if (piece.empty()) continue;
            if ((piece.front() == ' ' || piece.front() == '\n' || piece.front() == '\t') && !current.text.empty() && valid_utf8(current.text)) finish_word();
            current.text += piece;
            // Zero-width sentence punctuation has text but no acoustic extent.
            // Keep it verbatim without replacing valid lexical-token anchors;
            // mixed/alphanumeric pieces never qualify for this exception.
            const bool zero_width_punctuation = data.t0 >= 0 && data.t0 == data.t1
                && piece.find_first_not_of(" \t\n.,!?;:\"'()[]{}") == std::string::npos;
            if (!zero_width_punctuation) {
                if (data.t0 < 0 || data.t1 <= data.t0) {
                    evidence = false; current_usable = false; ++diagnostic.invalid_intervals;
                    diagnostic.reject("non_positive_interval", index);
                } else {
                    if (current.start < 0) current.start = data.t0 * 10;
                    current.end = data.t1 * 10;
                }
            }
            current.probability += data.p; ++current.tokens;
        }
        finish_word();
        std::string joined; int64_t previous = start;
        diagnostic.candidates += words.size();
        for (size_t word_index = 0; word_index < words.size(); ++word_index) {
            const auto &word = words[word_index];
            joined += word.text;
            if (!diagnostic.has_range) {
                diagnostic.minimum_start = word.start; diagnostic.maximum_end = word.end; diagnostic.has_range = true;
            } else {
                diagnostic.minimum_start = std::min(diagnostic.minimum_start, word.start);
                diagnostic.maximum_end = std::max(diagnostic.maximum_end, word.end);
            }
            auto reject = [&](const char *reason) { evidence = false; usable[word_index] = false; diagnostic.reject(reason, index); };
            if (!valid_utf8(word.text)) { ++diagnostic.invalid_utf8_words; reject("invalid_utf8"); }
            if (word.start < previous) { ++diagnostic.overlaps; reject("start_before_previous"); }
            if (word.end <= word.start) { ++diagnostic.invalid_intervals; reject("non_positive_interval"); }
            if (word.start < start || word.end > end) { ++diagnostic.out_of_bounds; reject("outside_segment"); }
            if (!std::isfinite(word.probability) || word.probability < 0 || word.probability > word.tokens) {
                ++diagnostic.invalid_probabilities; reject("invalid_probability");
            }
            if constexpr (partial_word_evidence) {
                if (usable[word_index]) previous = word.end;
            } else {
                previous = word.end;
            }
        }
        if (joined != text) { evidence = false; ++diagnostic.text_mismatches; diagnostic.reject("text_mismatch", index); }
        if (!evidence) ++diagnostic.rejected_segments;
        if constexpr (!partial_word_evidence) {
            if (!evidence) std::fill(usable.begin(), usable.end(), false);
        }
        if (!first_segment) chunk << ',';
        first_segment = false;
        chunk << "{\"start\":" << (start + offset_ms) / 1000.0 << ",\"end\":" << (end + offset_ms) / 1000.0 << ",\"text\":" << quote(text) << ",\"words\":[";
        {
            bool first_word = true;
            for (size_t word_index = 0; word_index < words.size(); ++word_index) {
                if (!usable[word_index]) continue;
                const auto &word = words[word_index];
                if (!first_word) chunk << ',';
                first_word = false;
                chunk << "{\"word\":" << quote(word.text) << ",\"start\":" << (word.start + offset_ms) / 1000.0 << ",\"end\":" << (word.end + offset_ms) / 1000.0 << ",\"probability\":" << word.probability / word.tokens << '}';
            }
        }
        chunk << "]}";
    }
    output.segments = chunk.str();
    return output;
}

// One model and PCM descriptor per session. Each next() performs exactly the
// caller's one original-frame window; it never prefetches or sends an ACK.
class ChunkSession {
    Wave wave;
    std::string language;
    int threads;
    std::shared_ptr<std::atomic_bool> cancelled;
    std::unique_ptr<whisper_context, decltype(&whisper_free)> context{nullptr, whisper_free};
    AllocationValues allocations{};
    uint64_t expected_start;
    bool closing = false;
    bool failed_call = false;
    bool close_unconfirmed = false;
    bool model_load_attempted = false;
public:
    ChunkSession(const std::string &audio, std::string language_value,
                 int threads_value, const std::shared_ptr<std::atomic_bool> &cancelled_value,
                 uint32_t rate, uint16_t channels, uint64_t total_frames, uint64_t resume_start)
        : wave(audio), language(std::move(language_value)), threads(threads_value),
          cancelled(cancelled_value), expected_start(resume_start) {
        if (wave.rate != rate || wave.channels != channels || wave.frames != total_frames ||
            resume_start >= total_frames || resume_start % (static_cast<uint64_t>(rate) * 30) != 0 ||
            whisper_lang_id(language.c_str()) < 0) throw std::runtime_error("Invalid explicit ASR session input");
        if (cancelled->load()) throw std::runtime_error("Local ASR cancelled");
    }
    void load_model(const std::string &model) {
        if (closing || model_load_attempted) throw std::runtime_error("ASR model load already attempted");
        model_load_attempted = true;
        if (cancelled->load()) throw std::runtime_error("Local ASR cancelled");
        AllocationCapture capture;
        auto configuration = whisper_context_default_params();
#ifdef LINEWISE_WINDOWS_CUDA_REQUIRED
        configure_cuda_context(configuration, ggml_backend_cuda_get_device_count());
#else
        configuration.use_gpu = false; configuration.flash_attn = false;
#endif
        context.reset(whisper_init_from_file_with_params(model.c_str(), configuration));
        allocations = capture.values;
        if (!context) throw std::runtime_error("Local model could not be loaded");
#ifdef LINEWISE_WINDOWS_CUDA_REQUIRED
        // Upstream can keep only its CPU backend after a CUDA init failure.
        // Refuse that initialized context rather than beginning slow inference.
        capture.cuda_evidence.require_initialized();
#endif
        if (cancelled->load()) throw std::runtime_error("Local ASR cancelled");
    }
    std::string next(uint64_t start_frame, uint64_t end_frame) {
        if (closing || failed_call || !context || start_frame != expected_start || start_frame >= wave.frames ||
            end_frame != std::min(start_frame + static_cast<uint64_t>(wave.rate) * 30, wave.frames))
            throw std::runtime_error("ASR session window mismatch");
        if (cancelled->load()) throw std::runtime_error("Local ASR cancelled");
        failed_call = true;
        wave.seek_frame(start_frame);
        ChunkOutput output;
        try {
            output = infer_chunk(context.get(), wave, end_frame - start_frame, language, threads, *cancelled, 0, true);
        } catch (const linewise::SegmentProjectionFailure &) {
            // The engine completed without observing abort. Preserve all original
            // returned segment evidence before shared Rust attempts cue validation.
            // The caller still persists and validates this raw before requesting
            // another window. Do not advance if evidence capture/JSON assembly throws.
            std::vector<linewise::EngineSegmentEvidence> original;
            for (int index = 0; index < whisper_full_n_segments(context.get()); ++index) {
                original.push_back({index, whisper_full_get_segment_t0(context.get(), index),
                    whisper_full_get_segment_t1(context.get(), index),
                    whisper_full_get_segment_text(context.get(), index)});
            }
            auto raw = "{\"language\":" + quote(language) +
                ",\"runtime\":{\"complete\":true,\"cancelled_after_completion\":" +
                (cancelled->load() ? "true" : "false") + "},\"failed_projection\":" +
                linewise::failed_projection_json(original) + "}";
            expected_start = end_frame; failed_call = false;
            return raw;
        }
        // No global offset here: the shared Rust validator adds it exactly once.
        const auto raw = "{\"language\":" + quote(language) + ",\"segments\":[" + output.segments +
            "],\"runtime\":{\"complete\":true,\"cancelled_after_completion\":" + (cancelled->load() ? "true" : "false") +
            ",\"max_rss_kb\":" + std::to_string(peak_rss_kb()) +
            ",\"word_evidence\":" + output.evidence.json() +
            ",\"initial_allocated_mb\":" + session_allocation_json(allocations) +
            ",\"decoder_init_overlay\":" + quote(decoder_init_overlay) +
            ",\"context_policy\":\"independent\",\"engine\":\"whisper.cpp-1.9.5\""
#ifdef LINEWISE_WINDOWS_CUDA_REQUIRED
            ",\"backend\":\"cuda\",\"backend_policy\":\"cuda-required-v1\""
#endif
            "}}";
        expected_start = end_frame; failed_call = false;
        return raw;
    }
    void close() {
        closing = true;
        if (close_unconfirmed) throw std::runtime_error("ASR session close remains unconfirmed");
        std::exception_ptr error;
        try { wave.close(); } catch (...) { error = std::current_exception(); }
        context.reset();
        if (error) { close_unconfirmed = true; std::rethrow_exception(error); }
    }
};
