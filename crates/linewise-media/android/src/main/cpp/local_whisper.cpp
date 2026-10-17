#include <jni.h>
#include <whisper.h>
#include "native_response.hpp"
#include "native_publish.hpp"
#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cctype>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <iomanip>
#include <locale>
#include <map>
#include <memory>
#include <mutex>
#include <sstream>
#include <stdexcept>
#include <string>
#include <sys/resource.h>
#include <vector>

namespace {
std::mutex jobs_mutex;
std::map<jlong, std::shared_ptr<std::atomic_bool>> jobs;
std::once_flag logger_once;
#ifdef LINEWISE_DECODER_INIT_OVERLAY
constexpr const char *decoder_init_overlay = "decoder-init-batch32-v1";
#else
constexpr const char *decoder_init_overlay = "none";
#endif

struct AllocationMetric { const char *name; const char *prefix; };
constexpr AllocationMetric allocation_metrics[] = {
    {"model", "whisper_model_load: model size"},
    {"kv_self", "whisper_init_state: kv self size"},
    {"kv_cross", "whisper_init_state: kv cross size"},
    {"kv_pad", "whisper_init_state: kv pad  size"},
    {"conv", "whisper_init_state: compute buffer (conv)"},
    {"encode", "whisper_init_state: compute buffer (encode)"},
    {"cross", "whisper_init_state: compute buffer (cross)"},
    {"decode", "whisper_init_state: compute buffer (decode)"},
};
using AllocationValues = std::array<double, sizeof(allocation_metrics) / sizeof(allocation_metrics[0])>;
thread_local AllocationValues *active_allocation_values = nullptr;

// Never log raw Whisper messages. Only exact numeric allocation lines from the
// pinned implementation are admitted, without paths, audio or transcript text.
void capture_allocation(ggml_log_level, const char *text, void *) noexcept {
    if (!active_allocation_values || !text) return;
    for (size_t index = 0; index < active_allocation_values->size(); ++index) {
        const char *prefix = allocation_metrics[index].prefix;
        const size_t length = std::strlen(prefix);
        if (std::strncmp(text, prefix, length) != 0) continue;
        const char *cursor = text + length;
        while (std::isspace(static_cast<unsigned char>(*cursor))) ++cursor;
        if (*cursor++ != '=') continue;
        char *end = nullptr; const double value = std::strtod(cursor, &end);
        if (end == cursor || !std::isfinite(value) || value < 0) continue;
        while (std::isspace(static_cast<unsigned char>(*end))) ++end;
        if (std::strncmp(end, "MB", 2) != 0) continue;
        end += 2;
        while (std::isspace(static_cast<unsigned char>(*end))) ++end;
        if (*end != '\0') continue;
        (*active_allocation_values)[index] = value;
        return;
    }
}
struct AllocationCapture {
    AllocationValues values;
    AllocationValues *previous;
    AllocationCapture() : previous(active_allocation_values) { values.fill(-1); active_allocation_values = &values; }
    ~AllocationCapture() { active_allocation_values = previous; }
    std::string json() const {
        std::ostringstream output; output.imbue(std::locale::classic()); output << '{';
        bool first = true;
        for (size_t index = 0; index < values.size(); ++index) if (values[index] >= 0) {
            if (!first) output << ',';
            first = false;
            output << '"' << allocation_metrics[index].name << "\":" << values[index];
        }
        output << '}'; return output.str();
    }
};

std::string utf8(JNIEnv *env, jstring source) {
    const jchar *characters = env->GetStringChars(source, nullptr);
    if (!characters) throw std::runtime_error("String unavailable");
    const jsize length = env->GetStringLength(source);
    std::string result;
    for (jsize index = 0; index < length; ++index) {
        uint32_t point = characters[index];
        if (point >= 0xd800 && point <= 0xdbff && index + 1 < length && characters[index + 1] >= 0xdc00 && characters[index + 1] <= 0xdfff) {
            point = 0x10000 + ((point - 0xd800) << 10) + characters[++index] - 0xdc00;
        } else if (point >= 0xd800 && point <= 0xdfff) {
            env->ReleaseStringChars(source, characters);
            throw std::runtime_error("Invalid Unicode path");
        }
        if (point < 0x80) result += static_cast<char>(point);
        else if (point < 0x800) {
            result += static_cast<char>(0xc0 | (point >> 6)); result += static_cast<char>(0x80 | (point & 63));
        } else if (point < 0x10000) {
            result += static_cast<char>(0xe0 | (point >> 12)); result += static_cast<char>(0x80 | ((point >> 6) & 63)); result += static_cast<char>(0x80 | (point & 63));
        } else {
            result += static_cast<char>(0xf0 | (point >> 18)); result += static_cast<char>(0x80 | ((point >> 12) & 63)); result += static_cast<char>(0x80 | ((point >> 6) & 63)); result += static_cast<char>(0x80 | (point & 63));
        }
    }
    env->ReleaseStringChars(source, characters);
    return result;
}

std::string quote(const std::string &value) {
    std::ostringstream stream; stream.imbue(std::locale::classic()); stream << '"';
    for (unsigned char character : value) {
        if (character == '"' || character == '\\') stream << '\\' << character;
        else if (character < 32) stream << "\\u" << std::hex << std::setw(4) << std::setfill('0') << static_cast<int>(character) << std::dec;
        else stream << character;
    }
    stream << '"'; return stream.str();
}

bool valid_utf8(const std::string &value) {
    size_t index = 0;
    while (index < value.size()) {
        const unsigned char head = value[index++];
        if (head < 0x80) continue;
        int count; uint32_t point;
        if (head >= 0xc2 && head <= 0xdf) { count = 1; point = head & 31; }
        else if (head >= 0xe0 && head <= 0xef) { count = 2; point = head & 15; }
        else if (head >= 0xf0 && head <= 0xf4) { count = 3; point = head & 7; }
        else return false;
        if (index + count > value.size()) return false;
        for (int part = 0; part < count; ++part) {
            const unsigned char next = value[index++];
            if ((next & 0xc0) != 0x80) return false;
            point = (point << 6) | (next & 63);
        }
        if ((count == 1 && point < 0x80) || (count == 2 && point < 0x800) || (count == 3 && point < 0x10000)
            || (point >= 0xd800 && point <= 0xdfff) || point > 0x10ffff) return false;
    }
    return true;
}

uint16_t u16(const unsigned char *bytes) { return bytes[0] | (static_cast<uint16_t>(bytes[1]) << 8); }
uint32_t u32(const unsigned char *bytes) { return u16(bytes) | (static_cast<uint32_t>(u16(bytes + 2)) << 16); }

struct Wave {
    std::ifstream stream;
    uint32_t rate = 0;
    uint16_t channels = 0;
    uint64_t frames = 0;
    explicit Wave(const std::string &path) : stream(path, std::ios::binary) {
        unsigned char header[12];
        if (!stream.read(reinterpret_cast<char *>(header), 12) || std::string(reinterpret_cast<char *>(header), 4) != "RIFF" || std::string(reinterpret_cast<char *>(header + 8), 4) != "WAVE") throw std::runtime_error("ASR requires decoded PCM16 WAV");
        uint64_t data_position = 0; uint64_t data_size = 0;
        const uint64_t container_end = static_cast<uint64_t>(u32(header + 4)) + 8;
        while (stream && static_cast<uint64_t>(stream.tellg()) + 8 <= container_end) {
            unsigned char chunk[8]; if (!stream.read(reinterpret_cast<char *>(chunk), 8)) break;
            const uint32_t size = u32(chunk + 4); const auto position = static_cast<uint64_t>(stream.tellg());
            if (position + size > container_end) throw std::runtime_error("Truncated WAV chunk");
            const std::string kind(reinterpret_cast<char *>(chunk), 4);
            if (kind == "fmt ") {
                unsigned char format[16];
                if (size < 16 || !stream.read(reinterpret_cast<char *>(format), 16) || u16(format) != 1 || u16(format + 14) != 16) throw std::runtime_error("ASR requires PCM16");
                channels = u16(format + 2); rate = u32(format + 4);
                if (u16(format + 12) != channels * 2) throw std::runtime_error("Invalid PCM frame width");
            } else if (kind == "data") {
                if (data_position != 0) throw std::runtime_error("Multiple PCM data chunks");
                data_position = position; data_size = size;
            }
            stream.seekg(static_cast<std::streamoff>(position + size + size % 2));
        }
        if (rate < 8000 || rate > 384000 || channels < 1 || channels > 32 || data_position == 0 || data_size % (channels * 2) != 0) throw std::runtime_error("Invalid PCM format");
        frames = data_size / (channels * 2);
        if (frames == 0 || frames > static_cast<uint64_t>(rate) * 14400) throw std::runtime_error("ASR audio must be nonempty and at most four hours");
        stream.clear(); stream.seekg(0, std::ios::end);
        if (static_cast<uint64_t>(stream.tellg()) < data_position + data_size) throw std::runtime_error("Truncated PCM data");
        stream.seekg(static_cast<std::streamoff>(data_position));
    }
    std::vector<float> read(uint64_t count, const std::atomic_bool &cancelled) {
        std::vector<float> mono; mono.reserve(count);
        std::vector<unsigned char> block(65536 / (channels * 2) * (channels * 2));
        while (mono.size() < count) {
            if (cancelled.load()) throw std::runtime_error("Local ASR cancelled");
            const size_t frames_to_read = std::min<uint64_t>(count - mono.size(), block.size() / (channels * 2));
            const size_t bytes = frames_to_read * channels * 2;
            if (!stream.read(reinterpret_cast<char *>(block.data()), bytes)) throw std::runtime_error("Truncated PCM data");
            for (size_t frame = 0; frame < frames_to_read; ++frame) {
                double sum = 0;
                for (uint16_t channel = 0; channel < channels; ++channel) sum += static_cast<int16_t>(u16(block.data() + (frame * channels + channel) * 2)) / 32768.0;
                mono.push_back(static_cast<float>(sum / channels));
            }
        }
        return mono;
    }
};

// Windowed-sinc polyphase low-pass. Bounded to one 30s mono input window.
std::vector<float> resample(std::vector<float> input, uint32_t rate, const std::atomic_bool &cancelled) {
    if (rate == WHISPER_SAMPLE_RATE) return input;
    const double ratio = static_cast<double>(rate) / WHISPER_SAMPLE_RATE;
    const double cutoff = std::min(1.0, 1.0 / ratio) * 0.95;
    const int radius = static_cast<int>(std::ceil(16 * std::max(1.0, ratio)));
    constexpr int phases = 256; constexpr double pi = 3.14159265358979323846;
    std::vector<std::vector<double>> kernel(phases, std::vector<double>(radius * 2 + 1));
    for (int phase = 0; phase < phases; ++phase) {
        double sum = 0;
        for (int tap = -radius; tap <= radius; ++tap) {
            const double distance = tap - static_cast<double>(phase) / phases;
            const double sinc = std::abs(distance) < 1e-12 ? cutoff : std::sin(pi * cutoff * distance) / (pi * distance);
            const double window = std::abs(distance) > radius ? 0 : 0.5 + 0.5 * std::cos(pi * distance / radius);
            kernel[phase][tap + radius] = sinc * window; sum += sinc * window;
        }
        for (double &weight : kernel[phase]) weight /= sum;
    }
    const size_t count = static_cast<size_t>(std::llround(input.size() / ratio));
    std::vector<float> result(count);
    for (size_t frame = 0; frame < count; ++frame) {
        if (frame % 4096 == 0 && cancelled.load()) throw std::runtime_error("Local ASR cancelled");
        const double position = frame * ratio;
        const int64_t center = static_cast<int64_t>(position);
        const int phase = std::min(phases - 1, static_cast<int>((position - center) * phases));
        double value = 0;
        for (int tap = -radius; tap <= radius; ++tap) {
            const size_t source = static_cast<size_t>(std::clamp<int64_t>(center + tap, 0, input.size() - 1));
            value += input[source] * kernel[phase][tap + radius];
        }
        result[frame] = static_cast<float>(value);
    }
    return result;
}

struct Word { std::string text; int64_t start = -1, end = -1; double probability = 0; int tokens = 0; };

std::string transcribe(const std::string &model, const std::string &audio, const std::string &language, int threads, const std::shared_ptr<std::atomic_bool> &cancelled) {
    AllocationCapture allocations;
    if (whisper_lang_id(language.c_str()) < 0) throw std::runtime_error("Unsupported ASR language");
    Wave wave(audio);
    auto configuration = whisper_context_default_params(); configuration.use_gpu = false; configuration.flash_attn = false;
    std::unique_ptr<whisper_context, decltype(&whisper_free)> context(whisper_init_from_file_with_params(model.c_str(), configuration), whisper_free);
    if (!context) throw std::runtime_error("Local model could not be loaded");
    if (cancelled->load()) throw std::runtime_error("Local ASR cancelled");
    std::ostringstream segments; segments.imbue(std::locale::classic()); segments << std::setprecision(9);
    bool first_segment = true;
    uint64_t consumed = 0;
    const char *partial_code = nullptr;
    for (; consumed < wave.frames;) {
        try {
            const uint64_t chunk_frames = std::min<uint64_t>(static_cast<uint64_t>(wave.rate) * 30, wave.frames - consumed);
            auto samples = resample(wave.read(chunk_frames, *cancelled), wave.rate, *cancelled);
            auto parameters = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
            parameters.language = language.c_str(); parameters.n_threads = std::clamp(threads, 1, 4);
            parameters.print_realtime = false; parameters.print_progress = false; parameters.print_timestamps = false; parameters.print_special = false;
            parameters.token_timestamps = true; parameters.split_on_word = true; parameters.translate = false;
            linewise::ChunkAbort abort{*cancelled};
            parameters.abort_callback = linewise::ChunkAbort::poll;
            parameters.abort_callback_user_data = &abort;
            const int inference_status = whisper_full(context.get(), parameters, samples.data(), static_cast<int>(samples.size()));
            if (inference_status != 0 || abort.observed.load())
                throw std::runtime_error(cancelled->load() ? "Local ASR cancelled" : "Local ASR inference failed");
            // Commit a chunk only after all its JSON/evidence has been validated.
            // A failing later segment cannot leave half a JSON object in the prefix.
            std::ostringstream chunk; chunk.imbue(std::locale::classic()); chunk << std::setprecision(9);
            bool first_chunk_segment = true;
            const int64_t offset_ms = static_cast<int64_t>(consumed * 1000 / wave.rate);
            const int64_t chunk_ms = static_cast<int64_t>(chunk_frames * 1000 / wave.rate);
            for (int index = 0; index < whisper_full_n_segments(context.get()); ++index) {
                const std::string text = whisper_full_get_segment_text(context.get(), index);
                const int64_t start = whisper_full_get_segment_t0(context.get(), index) * 10;
                const int64_t end = std::min<int64_t>(whisper_full_get_segment_t1(context.get(), index) * 10, chunk_ms);
                if (text.empty()) continue;
                if (start < 0 || end <= start || !valid_utf8(text)) throw std::runtime_error("ASR returned invalid segment evidence");
                std::vector<Word> words; Word current; bool evidence = true;
                auto finish_word = [&]() { if (!current.text.empty()) { words.push_back(current); current = Word{}; } };
                for (int token = 0; token < whisper_full_n_tokens(context.get(), index); ++token) {
                    const auto data = whisper_full_get_token_data(context.get(), index, token);
                    if (data.id >= whisper_token_eot(context.get())) continue;
                    const std::string piece = whisper_full_get_token_text(context.get(), index, token);
                    if (piece.empty()) continue;
                    if ((piece.front() == ' ' || piece.front() == '\n' || piece.front() == '\t') && !current.text.empty() && valid_utf8(current.text)) finish_word();
                    current.text += piece;
                    if (current.start < 0) current.start = data.t0 * 10;
                    current.end = data.t1 * 10; current.probability += data.p; ++current.tokens;
                }
                finish_word();
                std::string joined; int64_t previous = start;
                for (const auto &word : words) {
                    joined += word.text;
                    if (!valid_utf8(word.text) || word.start < previous || word.end <= word.start || word.end > end || !std::isfinite(word.probability) || word.probability < 0 || word.probability > word.tokens) evidence = false;
                    previous = word.end;
                }
                if (joined != text) evidence = false;
                if (!first_chunk_segment) chunk << ',';
                first_chunk_segment = false;
                chunk << "{\"start\":" << (start + offset_ms) / 1000.0 << ",\"end\":" << (end + offset_ms) / 1000.0 << ",\"text\":" << quote(text) << ",\"words\":[";
                if (evidence) {
                    bool first_word = true;
                    for (const auto &word : words) {
                        if (!first_word) chunk << ',';
                        first_word = false;
                        chunk << "{\"word\":" << quote(word.text) << ",\"start\":" << (word.start + offset_ms) / 1000.0 << ",\"end\":" << (word.end + offset_ms) / 1000.0 << ",\"probability\":" << word.probability / word.tokens << '}';
                    }
                }
                chunk << "]}";
            }
            if (!first_chunk_segment) {
                if (!first_segment) segments << ',';
                segments << chunk.str(); first_segment = false;
            }
            consumed += chunk_frames;
            // The final successful chunk completes the response even if a cancel
            // request arrives now. Earlier chunks remain explicit partial evidence.
            if (consumed < wave.frames && cancelled->load()) { partial_code = "cancelled"; break; }
        } catch (const std::exception &) {
            if (consumed == 0) throw;
            partial_code = cancelled->load() ? "cancelled" : "chunk_failed";
            break;
        }
    }
    const bool complete = consumed == wave.frames;
    struct rusage usage{}; getrusage(RUSAGE_SELF, &usage);
    std::string completion = std::string("\"complete\":") + (complete ? "true" : "false") +
        ",\"cancelled_after_completion\":" + (complete && cancelled->load() ? "true" : "false");
    if (!complete) completion += ",\"completed_frames\":" + std::to_string(consumed) +
        ",\"total_frames\":" + std::to_string(wave.frames) + ",\"code\":" + quote(partial_code);
    return "{\"language\":" + quote(language) + (complete ? ",\"segments\":[" : ",\"partial_segments\":[") +
        segments.str() + "],\"runtime\":{" + completion + ",\"max_rss_kb\":" + std::to_string(usage.ru_maxrss) +
        ",\"initial_allocated_mb\":" + allocations.json() + ",\"decoder_init_overlay\":" + quote(decoder_init_overlay) +
        ",\"chunk_seconds\":30,\"flash_attention\":false,\"engine\":\"whisper.cpp-1.9.5\"}}";
}
}  // namespace

extern "C" JNIEXPORT jbyteArray JNICALL Java_dev_linewise_media_LocalWhisper_transcribeNative(JNIEnv *env, jobject, jstring model, jstring audio, jstring language, jint threads, jlong job) {
    std::call_once(logger_once, [] { whisper_log_set(capture_allocation, nullptr); });
    auto cancelled = std::make_shared<std::atomic_bool>(false);
    { std::lock_guard<std::mutex> lock(jobs_mutex); jobs[job] = cancelled; }
    struct Cleanup { jlong job; ~Cleanup() { std::lock_guard<std::mutex> lock(jobs_mutex); jobs.erase(job); } } cleanup{job};
    try {
        const std::string raw = transcribe(utf8(env, model), utf8(env, audio), utf8(env, language), threads, cancelled);
        const jsize length = linewise::byte_array_size(raw.size());
        auto result = env->NewByteArray(length);
        if (result) env->SetByteArrayRegion(result, 0, length, reinterpret_cast<const jbyte *>(raw.data()));
        return result;
    } catch (const std::exception &error) {
        const char *type = cancelled->load() ? "java/util/concurrent/CancellationException" : "java/lang/IllegalStateException";
        env->ThrowNew(env->FindClass(type), error.what()); return nullptr;
    }
}

extern "C" JNIEXPORT void JNICALL Java_dev_linewise_media_LocalWhisper_cancelNative(JNIEnv *, jobject, jlong job) {
    std::lock_guard<std::mutex> lock(jobs_mutex);
    auto found = jobs.find(job); if (found != jobs.end()) found->second->store(true);
}

extern "C" JNIEXPORT jint JNICALL Java_dev_linewise_media_NativeStageRunner_publishNative(JNIEnv *env, jclass, jstring source, jstring target) {
    try {
        const std::string from = utf8(env, source), to = utf8(env, target);
        if (from.find('\0') != std::string::npos || to.find('\0') != std::string::npos)
            return static_cast<jint>(linewise::PublishResult::Failed);
        return static_cast<jint>(linewise::publish_no_replace(from.c_str(), to.c_str()));
    } catch (...) {
        return static_cast<jint>(linewise::PublishResult::Failed);
    }
}
