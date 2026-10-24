// Private pull-only worker. Rust owns admission, durable cursor, cancellation,
// and actual process/reader exit proof. No download, subprocess or task policy.
#include "shared_engine.hpp"
#include "json.hpp"
#include <bcrypt.h>
#include <fcntl.h>
#include <io.h>
#include <cstdio>
#include <set>
using Json = nlohmann::json;
namespace {
constexpr size_t max_frame = 128 * 1024;
constexpr size_t max_raw = 16 * 1024 * 1024;
std::string sha256(const std::string &bytes) {
    BCRYPT_ALG_HANDLE algorithm = nullptr;
    BCRYPT_HASH_HANDLE hash = nullptr;
    std::vector<unsigned char> object;
    struct Cleanup {
        BCRYPT_ALG_HANDLE &algorithm; BCRYPT_HASH_HANDLE &hash;
        ~Cleanup() { if (hash) BCryptDestroyHash(hash); if (algorithm) BCryptCloseAlgorithmProvider(algorithm, 0); }
    } cleanup{algorithm, hash};
    if (BCryptOpenAlgorithmProvider(&algorithm, BCRYPT_SHA256_ALGORITHM, nullptr, 0) < 0) throw std::runtime_error("hash unavailable");
    DWORD size = 0, received = 0;
    if (BCryptGetProperty(algorithm, BCRYPT_OBJECT_LENGTH, reinterpret_cast<PUCHAR>(&size), sizeof(size), &received, 0) < 0) throw std::runtime_error("hash unavailable");
    object.resize(size);
    std::vector<unsigned char> digest(32);
    if (BCryptCreateHash(algorithm, &hash, object.data(), size, nullptr, 0, 0) < 0 ||
        BCryptHashData(hash, reinterpret_cast<PUCHAR>(const_cast<char *>(bytes.data())), static_cast<ULONG>(bytes.size()), 0) < 0 ||
        BCryptFinishHash(hash, digest.data(), static_cast<ULONG>(digest.size()), 0) < 0) throw std::runtime_error("hash unavailable");
    std::ostringstream output; output << std::hex << std::setfill('0');
    for (const auto value : digest) output << std::setw(2) << static_cast<unsigned>(value);
    return output.str();
}
void publish(const std::filesystem::path &path, const std::string &payload) {
    if (payload.size() > max_raw) throw std::runtime_error("raw too large");
    auto part = path; part += L".part";
    HANDLE file = CreateFileW(part.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (file == INVALID_HANDLE_VALUE) throw std::runtime_error("raw publication unavailable");
    DWORD written = 0;
    const bool flushed = WriteFile(file, payload.data(), static_cast<DWORD>(payload.size()), &written, nullptr) &&
        written == payload.size() && FlushFileBuffers(file);
    const bool closed = CloseHandle(file) != 0;
    // No REPLACE_EXISTING: a failed/lost ACK cannot overwrite earlier evidence.
    if (!flushed || !closed || !MoveFileExW(part.c_str(), path.c_str(), MOVEFILE_WRITE_THROUGH)) throw std::runtime_error("raw publication unconfirmed");
}
void fields(const Json &value, std::initializer_list<const char *> expected) {
    if (!value.is_object() || value.size() != expected.size()) throw std::runtime_error("invalid fields");
    for (const auto *key : expected) if (!value.contains(key)) throw std::runtime_error("missing field");
}
uint64_t number(const Json &value) {
    if (!value.is_number_unsigned()) throw std::runtime_error("invalid integer");
    return value.get<uint64_t>();
}
class Worker {
    std::unique_ptr<linewise_whisper::ChunkSession> session;
    std::shared_ptr<std::atomic_bool> cancelled = std::make_shared<std::atomic_bool>(false);
    Json key, plan;
    std::string plan_id;
    uint64_t sequence = 0;
public:
    ~Worker() { if (session) { try { session->close(); } catch (...) {} } }
    void dispatch(const Json &frame) {
        fields(frame, {"version","execution","plan_id","sequence","operation","body"});
        if (frame.at("version") != 1 || number(frame.at("sequence")) != sequence + 1) throw std::runtime_error("invalid protocol");
        const auto operation = frame.at("operation").get<std::string>();
        if (sequence == 0) {
            if (operation != "load") throw std::runtime_error("load required");
            key = frame.at("execution"); plan_id = frame.at("plan_id").get<std::string>();
        } else if (key != frame.at("execution") || plan_id != frame.at("plan_id")) throw std::runtime_error("session mismatch");
        ++sequence;
        const auto &body = frame.at("body");
        if (operation == "load") {
            if (session) throw std::runtime_error("already loaded");
            fields(body, {"pcm_path","model_path","threads","plan","resume_start_frame"});
            plan = body.at("plan");
            const auto rate = number(plan.at("sample_rate"));
            const auto channels = number(plan.at("channels"));
            const auto threads = number(body.at("threads"));
            if (plan.at("version") != 1 || plan.at("context_policy") != "independent" ||
                rate > 384000 || channels > 32 || threads < 1 || threads > 4 ||
                number(plan.at("chunk_frames")) != rate * 30) throw std::runtime_error("invalid plan");
            auto language = plan.at("language").get<std::string>(); language = language.substr(0, language.find('-'));
            session = std::make_unique<linewise_whisper::ChunkSession>(body.at("pcm_path").get<std::string>(), language,
                static_cast<int>(threads), cancelled, static_cast<uint32_t>(rate), static_cast<uint16_t>(channels),
                number(plan.at("total_frames")), number(body.at("resume_start_frame")));
            session->load_model(body.at("model_path").get<std::string>());
        } else if (operation == "next") {
            if (!session) throw std::runtime_error("not loaded");
            fields(body, {"window","final_path"});
            const auto &window = body.at("window"); fields(window, {"index","start_frame","end_frame"});
            const auto index = number(window.at("index"));
            const auto start = number(window.at("start_frame"));
            const auto end = number(window.at("end_frame"));
            if (start != index * number(plan.at("chunk_frames"))) throw std::runtime_error("unauthorized window");
            const auto path = std::filesystem::u8path(body.at("final_path").get<std::string>());
            std::ostringstream filename; filename << "chunk-" << std::setw(6) << std::setfill('0') << index << ".json";
            if (path.filename() != filename.str() || !std::filesystem::equivalent(path.parent_path(), std::filesystem::current_path()) ||
                std::filesystem::exists(path)) throw std::runtime_error("invalid final path");
            const auto response = session->next(start, end);
            Json metadata = {{"version",2},{"plan_id",plan_id},{"execution",key},{"window",window},
                {"complete",true},{"response_sha256",sha256(response)}};
            auto payload = metadata.dump(); payload.pop_back(); payload += ",\"response\":" + response + "}";
            publish(path, payload);
        } else throw std::runtime_error("invalid operation");
    }
};
bool read_frame(std::string &line) {
    line.clear();
    for (size_t count = 0; count <= max_frame; ++count) {
        const int character = std::getc(stdin);
        if (character == EOF) return false;
        if (character == '\n') return true;
        line.push_back(static_cast<char>(character));
    }
    return false;
}
}
int main(int argc, char **argv) {
    const bool probe_gpu = argc == 2 && std::string(argv[1]) == "--probe-gpu";
    if (argc != 1 && !probe_gpu) return 2;
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    const int wire_fd = _dup(_fileno(stdout));
    if (wire_fd < 0) return 2;
    FILE *wire = _fdopen(wire_fd, "wb");
    if (!wire) { _close(wire_fd); return 2; }
    FILE *sink = nullptr;
    if (freopen_s(&sink, "NUL", "wb", stdout) != 0) { fclose(wire); return 2; }
    std::call_once(linewise_whisper::logger_once, [] { whisper_log_set(linewise_whisper::capture_allocation, nullptr); });
    int result = 0;
    if (probe_gpu) {
        bool available = false;
#ifdef LINEWISE_WINDOWS_CUDA_REQUIRED
        try { available = linewise_whisper::probe_cuda_device(); } catch (...) {}
#endif
        const Json capability = {{"version",1},{"backend","cuda"},{"policy","cuda-required-v1"},
            {"available",available},{"code",available ? Json(nullptr) : Json("native.cuda_unavailable")}};
        const auto bytes = capability.dump() + "\n";
        const bool written = std::fwrite(bytes.data(), 1, bytes.size(), wire) == bytes.size();
        const bool closed = fclose(wire) == 0;
        return written && closed ? (available ? 0 : 3) : 3;
    }
    try {
        Worker worker;
        std::string line;
        while (read_frame(line)) {
            const auto frame = Json::parse(line);
            worker.dispatch(frame);
            const Json ack = {{"version",1},{"execution",frame.at("execution")},{"plan_id",frame.at("plan_id")},
                {"sequence",frame.at("sequence")},{"operation",frame.at("operation")},{"status","ok"},{"code",nullptr}};
            const auto bytes = ack.dump() + "\n";
            if (std::fwrite(bytes.data(), 1, bytes.size(), wire) != bytes.size() || std::fflush(wire) != 0) throw std::runtime_error("ack unavailable");
        }
    } catch (...) { result = 3; } // No source paths, transcript or exception text on the wire.
    if (fclose(wire) != 0) result = 3;
    return result;
}
