// Standalone diagnostic, never linked into the application.
// API basis: Microsoft WASAPI Loopback Recording / IAudioCaptureClient::GetBuffer.
// A loopback endpoint is not proof of acoustic speaker silence.
#define NOMINMAX
#include <windows.h>
#include <audioclient.h>
#include <mmdeviceapi.h>
#include <wrl/client.h>
#include <filesystem>
#include <cstdint>
#include <iostream>
#include <sstream>
#include <stdexcept>
#include <string>
#include <vector>

using Microsoft::WRL::ComPtr;

static void check(HRESULT value, const char* operation) {
    if (FAILED(value)) {
        std::ostringstream out;
        out << operation << " HRESULT=0x" << std::hex << static_cast<unsigned long>(value);
        throw std::runtime_error(out.str());
    }
}

static std::string utf8(const wchar_t* value) {
    const int count = WideCharToMultiByte(CP_UTF8, 0, value, -1, nullptr, 0, nullptr, nullptr);
    if (count < 1) throw std::runtime_error("endpoint UTF-8 conversion failed");
    std::string out(static_cast<size_t>(count), '\0');
    WideCharToMultiByte(CP_UTF8, 0, value, -1, out.data(), count, nullptr, nullptr);
    out.pop_back();
    return out;
}

static std::string json_string(const std::string& value) {
    std::string out = "\"";
    for (unsigned char c : value) {
        if (c == '"' || c == '\\') out += '\\';
        if (c < 0x20) throw std::runtime_error("unexpected endpoint control character");
        out += static_cast<char>(c);
    }
    return out + "\"";
}

struct Output {
    HANDLE value;
    explicit Output(const std::filesystem::path& path)
        : value(CreateFileW(path.c_str(), GENERIC_WRITE, FILE_SHARE_READ, nullptr,
                            CREATE_NEW, FILE_ATTRIBUTE_NORMAL, nullptr)) {
        if (value == INVALID_HANDLE_VALUE) throw std::runtime_error("capture output creation failed");
    }
    ~Output() { if (value != INVALID_HANDLE_VALUE) CloseHandle(value); }
    void write(const void* bytes, DWORD size) {
        DWORD done = 0;
        if (!WriteFile(value, bytes, size, &done, nullptr) || done != size)
            throw std::runtime_error("capture output write failed");
    }
    void line(const std::string& text) {
        const auto line = text + "\n";
        write(line.data(), static_cast<DWORD>(line.size()));
    }
    void flush() { if (!FlushFileBuffers(value)) throw std::runtime_error("capture flush failed"); }
};

int wmain(int argc, wchar_t** argv) {
    if (argc != 4) {
        std::cerr << "usage: windows_loopback_capture <fresh-output-dir> <stop-file> <max-seconds>\n";
        return 2;
    }
    bool com = false;
    bool started = false;
    ComPtr<IAudioClient> audio;
    WAVEFORMATEX* format = nullptr;
    try {
        const int maximum_seconds = std::stoi(argv[3]);
        if (maximum_seconds < 1 || maximum_seconds > 180)
            throw std::runtime_error("capture duration must be 1..180 seconds");
        check(CoInitializeEx(nullptr, COINIT_MULTITHREADED), "CoInitializeEx");
        com = true;
        ComPtr<IMMDeviceEnumerator> enumerator;
        check(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL,
                               IID_PPV_ARGS(&enumerator)), "CreateDeviceEnumerator");
        ComPtr<IMMDevice> endpoint;
        check(enumerator->GetDefaultAudioEndpoint(eRender, eConsole, &endpoint), "DefaultEndpoint");
        LPWSTR id = nullptr;
        check(endpoint->GetId(&id), "EndpointId");
        const auto endpoint_id = utf8(id);
        CoTaskMemFree(id);
        check(endpoint->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr,
                                 reinterpret_cast<void**>(audio.GetAddressOf())), "ActivateAudioClient");
        check(audio->GetMixFormat(&format), "GetMixFormat");
        unsigned int subformat = format->wFormatTag;
        unsigned int valid_bits = format->wBitsPerSample;
        if (format->wFormatTag == WAVE_FORMAT_EXTENSIBLE) {
            if (format->cbSize < 22) throw std::runtime_error("short extensible audio format");
            const auto extended = reinterpret_cast<WAVEFORMATEXTENSIBLE*>(format);
            subformat = extended->SubFormat.Data1;
            valid_bits = extended->Samples.wValidBitsPerSample;
        }
        if (!((subformat == WAVE_FORMAT_IEEE_FLOAT && format->wBitsPerSample == 32) ||
              (subformat == WAVE_FORMAT_PCM &&
               (format->wBitsPerSample == 16 || format->wBitsPerSample == 24 || format->wBitsPerSample == 32))))
            throw std::runtime_error("unsupported endpoint sample format");
        check(audio->Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
                                 1000000, 0, format, nullptr), "InitializeLoopback");
        ComPtr<IAudioCaptureClient> capture;
        check(audio->GetService(IID_PPV_ARGS(&capture)), "GetCaptureClient");
        LARGE_INTEGER frequency;
        if (!QueryPerformanceFrequency(&frequency)) throw std::runtime_error("QPC frequency unavailable");
        const std::filesystem::path output(argv[1]);
        Output samples(output / "capture.raw");
        Output packets(output / "packets.jsonl");
        std::ostringstream header;
        header << "{\"type\":\"format\",\"capture_tap\":\"wasapi_endpoint_loopback_unknown_hardware_or_engine_copy\","
               << "\"endpoint_id\":" << json_string(endpoint_id)
               << ",\"sample_rate\":" << format->nSamplesPerSec
               << ",\"channels\":" << format->nChannels
               << ",\"bits_per_sample\":" << format->wBitsPerSample
               << ",\"valid_bits\":" << valid_bits
               << ",\"subformat_tag\":" << subformat
               << ",\"block_align\":" << format->nBlockAlign
               << ",\"qpc_frequency\":" << frequency.QuadPart << "}";
        packets.line(header.str());
        packets.flush();
        check(audio->Start(), "StartCapture");
        started = true;
        std::cout << header.str() << std::endl;
        const auto began = GetTickCount64();
        uint64_t offset = 0;
        uint64_t packet_count = 0;
        const std::filesystem::path stop(argv[2]);
        while (GetTickCount64() - began < static_cast<ULONGLONG>(maximum_seconds) * 1000 &&
               GetFileAttributesW(stop.c_str()) == INVALID_FILE_ATTRIBUTES) {
            UINT32 available = 0;
            check(capture->GetNextPacketSize(&available), "GetNextPacketSize");
            while (available) {
                BYTE* data = nullptr;
                UINT32 frames = 0;
                DWORD flags = 0;
                UINT64 device_position = 0, qpc_100ns = 0;
                check(capture->GetBuffer(&data, &frames, &flags, &device_position, &qpc_100ns), "GetBuffer");
                const auto bytes = static_cast<DWORD>(frames * format->nBlockAlign);
                std::vector<BYTE> silence;
                if (flags & AUDCLNT_BUFFERFLAGS_SILENT) {
                    silence.resize(bytes);
                    data = silence.data();
                }
                try {
                    if (!data && bytes) throw std::runtime_error("non-silent packet has no sample data");
                    samples.write(data, bytes);
                    std::ostringstream line;
                    line << "{\"type\":\"packet\",\"byte_offset\":" << offset
                         << ",\"frames\":" << frames << ",\"flags\":" << flags
                         << ",\"device_frame_position\":" << device_position
                         << ",\"qpc_100ns\":" << qpc_100ns << "}";
                    packets.line(line.str());
                    offset += bytes;
                    packet_count++;
                } catch (...) {
                    capture->ReleaseBuffer(frames);
                    throw;
                }
                check(capture->ReleaseBuffer(frames), "ReleaseBuffer");
                check(capture->GetNextPacketSize(&available), "GetNextPacketSize");
            }
            Sleep(1);
        }
        check(audio->Stop(), "StopCapture");
        started = false;
        samples.flush();
        packets.flush();
        std::cout << "{\"type\":\"finished\",\"packets\":" << packet_count
                  << ",\"bytes\":" << offset << "}" << std::endl;
        CoTaskMemFree(format);
        format = nullptr;
        audio.Reset();
        capture.Reset();
        endpoint.Reset();
        enumerator.Reset();
        CoUninitialize();
        return 0;
    } catch (const std::exception& error) {
        if (started && audio) audio->Stop();
        if (format) CoTaskMemFree(format);
        audio.Reset();
        if (com) CoUninitialize();
        std::cerr << error.what() << std::endl;
        return 1;
    }
}
