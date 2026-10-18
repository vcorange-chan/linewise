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

#include "../../../../native-whisper/shared_engine.hpp"
using namespace linewise_whisper;
namespace {
std::mutex jobs_mutex;
std::map<jlong, std::shared_ptr<std::atomic_bool>> jobs;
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

struct ChunkSessionSlot {
    std::mutex mutex;
    std::shared_ptr<std::atomic_bool> cancelled = std::make_shared<std::atomic_bool>(false);
    std::unique_ptr<ChunkSession> session;
};
std::mutex sessions_mutex;
std::map<jlong, std::shared_ptr<ChunkSessionSlot>> sessions;

std::shared_ptr<ChunkSessionSlot> session_slot(jlong id) {
    std::lock_guard<std::mutex> lock(sessions_mutex);
    const auto found = sessions.find(id);
    if (found == sessions.end()) throw std::runtime_error("ASR session is unavailable");
    return found->second;
}
void open_chunk_session(jlong id, const std::string &model, const std::string &audio,
                        const std::string &language, int threads, uint32_t rate,
                        uint16_t channels, uint64_t frames, uint64_t resume_start) {
    if (id <= 0) throw std::runtime_error("Invalid ASR session identity");
    auto slot = std::make_shared<ChunkSessionSlot>();
    {
        std::lock_guard<std::mutex> lock(sessions_mutex);
        if (!sessions.emplace(id, slot).second) throw std::runtime_error("ASR session already exists");
    }
    // A failed load retains its slot for an explicit owner close. Exceptions are
    // not a stop receipt and cannot make the caller lose its native handle.
    std::lock_guard<std::mutex> lock(slot->mutex);
    slot->session = std::make_unique<ChunkSession>(audio, language, threads, slot->cancelled,
                                                  rate, channels, frames, resume_start);
    slot->session->load_model(model);
}
std::string next_chunk_session(jlong id, uint64_t start, uint64_t end) {
    auto slot = session_slot(id);
    std::unique_lock<std::mutex> lock(slot->mutex, std::try_to_lock);
    if (!lock.owns_lock() || !slot->session) throw std::runtime_error("ASR session is busy or closed");
    return slot->session->next(start, end);
}
void cancel_chunk_session(jlong id) {
    std::lock_guard<std::mutex> lock(sessions_mutex);
    const auto found = sessions.find(id);
    if (found != sessions.end()) found->second->cancelled->store(true);
}
void close_chunk_session(jlong id) {
    std::shared_ptr<ChunkSessionSlot> slot;
    {
        std::lock_guard<std::mutex> lock(sessions_mutex);
        const auto found = sessions.find(id);
        if (found == sessions.end()) return;
        slot = found->second;
    }
    // Never hold the registry lock while waiting for an actual active call.
    std::lock_guard<std::mutex> call_lock(slot->mutex);
    if (slot->session) slot->session->close();
    slot->session.reset();
    std::lock_guard<std::mutex> lock(sessions_mutex);
    const auto found = sessions.find(id);
    if (found != sessions.end() && found->second == slot) sessions.erase(found);
}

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
    std::ostringstream diagnostics; bool first_diagnostic = true;
    uint64_t consumed = 0;
    const char *partial_code = nullptr;
    for (; consumed < wave.frames;) {
        try {
            const uint64_t chunk_frames = std::min<uint64_t>(static_cast<uint64_t>(wave.rate) * 30, wave.frames - consumed);
            auto chunk = infer_chunk(context.get(), wave, chunk_frames, language, threads, *cancelled,
                                     static_cast<int64_t>(consumed * 1000 / wave.rate), false);
            if (!chunk.segments.empty()) {
                if (!first_segment) segments << ',';
                segments << chunk.segments; first_segment = false;
            }
            if (!first_diagnostic) diagnostics << ',';
            diagnostics << chunk.evidence.json(); first_diagnostic = false;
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
        ",\"word_evidence\":[" + diagnostics.str() + "]" +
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

extern "C" JNIEXPORT void JNICALL Java_dev_linewise_media_LocalWhisperSession_openNative(
        JNIEnv *env, jclass, jlong id, jstring model, jstring audio, jstring language,
        jint threads, jint rate, jint channels, jlong frames, jlong resume_start) {
    std::call_once(logger_once, [] { whisper_log_set(capture_allocation, nullptr); });
    try {
        if (rate < 8000 || rate > 384000 || channels < 1 || channels > 32 || frames <= 0 || resume_start < 0)
            throw std::runtime_error("Invalid ASR session frame metadata");
        open_chunk_session(id, utf8(env, model), utf8(env, audio), utf8(env, language), threads,
                           static_cast<uint32_t>(rate), static_cast<uint16_t>(channels),
                           static_cast<uint64_t>(frames), static_cast<uint64_t>(resume_start));
    } catch (const std::exception &) {
        env->ThrowNew(env->FindClass("java/lang/IllegalStateException"), "ASR session open failed");
    }
}
extern "C" JNIEXPORT jbyteArray JNICALL Java_dev_linewise_media_LocalWhisperSession_nextNative(
        JNIEnv *env, jclass, jlong id, jlong start, jlong end) {
    try {
        if (start < 0 || end <= start) throw std::runtime_error("Invalid ASR session window");
        const auto raw = next_chunk_session(id, static_cast<uint64_t>(start), static_cast<uint64_t>(end));
        const jsize size = linewise::byte_array_size(raw.size());
        auto result = env->NewByteArray(size);
        if (result) env->SetByteArrayRegion(result, 0, size, reinterpret_cast<const jbyte *>(raw.data()));
        return result;
    } catch (const std::exception &) {
        bool cancelled = false;
        { std::lock_guard<std::mutex> lock(sessions_mutex); const auto found = sessions.find(id);
          if (found != sessions.end()) cancelled = found->second->cancelled->load(); }
        env->ThrowNew(env->FindClass(cancelled ? "java/util/concurrent/CancellationException" : "java/lang/IllegalStateException"),
                      "ASR session chunk failed");
        return nullptr;
    }
}
extern "C" JNIEXPORT void JNICALL Java_dev_linewise_media_LocalWhisperSession_cancelNative(JNIEnv *, jclass, jlong id) {
    cancel_chunk_session(id);
}
extern "C" JNIEXPORT void JNICALL Java_dev_linewise_media_LocalWhisperSession_closeNative(JNIEnv *env, jclass, jlong id) {
    try { close_chunk_session(id); }
    catch (...) { env->ThrowNew(env->FindClass("java/lang/IllegalStateException"), "ASR session close unconfirmed"); }
}
