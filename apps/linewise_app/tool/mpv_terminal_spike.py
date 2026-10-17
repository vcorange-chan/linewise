"""Pinned-source AO counterexample and diagnostic patch draft, never product code.

Reads an explicitly prepared official source cache. No downloads, audio device,
full mpv build, or modifications to that cache are performed by this tool.
Generated excerpts retain upstream LGPL notices in the local harness only.
"""
import argparse
from datetime import datetime, timezone
import difflib
import hashlib
import json
from pathlib import Path


COMMIT = "652a1dd907"
PINNED = {
    "player/audio.c": "2d19e99b4577f9a09cc2663e45c5b60fe5d987b1d2f94b5af16fae2105a544c1",
    "player/command.c": "b6bf28c872507a16fc9f203c224fea4d75dc9277b5487b9eb090fad5fb617883",
    "audio/out/buffer.c": "fbbebbba661e6f9f6d7bd4264972a1e0ddb2f173fbb38e20dd326a05b4de1595",
    "audio/out/ao_wasapi.c": "4024990cf5325e1dead6942ad0b2accc39b9c230ce11b68b30c720b533f9e467",
    "libmpv/client.h": "881b4efe23976d5e9bd7ed21ef990cdee40353ecc705ee8d77ec5e3c470e184a",
    "DOCS/man/input.rst": "ad9aa4aa5a0ca9343c000c4e45de6149c88070bdb4e51c47ac029a75e27c26d3",
}


def require(value, message):
    if not value:
        raise RuntimeError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def function(source, signature):
    begin = source.index(signature)
    brace = source.index("{", begin)
    depth = 1
    cursor = brace + 1
    while depth:
        depth += (source[cursor] == "{") - (source[cursor] == "}")
        cursor += 1
    return source[begin:cursor]


PRELUDE = r'''
#include <algorithm>
#include <cassert>
#include <cmath>
#include <cstdint>
#include <iostream>
constexpr int STATUS_PLAYING=3, STATUS_EOF=5;
constexpr int M_PROPERTY_UNAVAILABLE=-1;
constexpr double MP_NOPTS_VALUE=-1e20;
#define MPMAX(a,b) ((a) > (b) ? (a) : (b))
#define TA_FREEP(p) (*(p)=nullptr)
struct ao;
struct mp_pcm_state { double delay; };
struct fake_queue { int samples=0; };
struct fake_frame { int size=0; };
struct driver { bool write=false; void (*reset)(ao*)=nullptr; };
struct buffer_state {
    int lock=0,wakeup=0;
    int64_t end_time_us=0;
    fake_queue *queue=nullptr;
    fake_frame *pending=nullptr;
    void *filter_root=nullptr;
    bool playing=true,paused=false,streaming=true;
    bool recover_pause=false,hw_paused=false;
};
struct ao {
    struct buffer_state *buffer_state=nullptr;
    struct driver *driver=nullptr;
    bool stream_silence=false;
    int samplerate=48000;
    void (*wakeup_cb)(void*)=nullptr;
    void *wakeup_ctx=nullptr;
};
struct ao_chain { double last_out_pts=MP_NOPTS_VALUE; };
struct MPContext {
    struct ao_chain *ao_chain=nullptr;
    struct ao *ao=nullptr;
    double audio_speed=1;
    bool playback_initialized=true;
    int audio_status=STATUS_PLAYING;
};
struct m_property {};
static int64_t fake_now_us=1000000;
static int fake_read_count=120;
static bool dummy_eof=false, reset_requested=false, actual_stop_completed=false;
void pthread_mutex_lock(int*) {}
void pthread_mutex_unlock(int*) {}
void pthread_cond_broadcast(int*) {}
int64_t mp_time_us() { return fake_now_us; }
int mp_async_queue_get_samples(fake_queue *q) { return q->samples; }
int mp_aframe_get_size(fake_frame *f) { return f->size; }
void mp_async_queue_reset(fake_queue *q) { q->samples=0; }
void mp_filter_reset(void*) {}
void mp_async_queue_resume_reading(fake_queue*) {}
void ao_wakeup_playthread(ao*) {}
void get_dev_state(ao*,mp_pcm_state *s) { s->delay=0; }
int read_buffer(ao*,void**,int,bool *eof) { *eof=true; return fake_read_count; }
int property_time(int,void *out,double pts) { *static_cast<double*>(out)=pts; return 1; }
void noop(void*) {}
// Matches the stock WASAPI reset entry: schedules the request without waiting
// for AudioThread's IAudioClient_Stop. This is a controlled port, not real IO.
void schedule_reset(ao*) { reset_requested=true; }
'''

ORACLE = r'''
int main() {
    fake_queue queue;
    struct buffer_state buffer;
    buffer.queue=&queue;
    struct driver output_driver;
    output_driver.reset=schedule_reset;
    struct ao output;
    output.buffer_state=&buffer;
    output.driver=&output_driver;
    output.wakeup_cb=noop;
    struct ao_chain chain;
    chain.last_out_pts=.4;
    MPContext context;
    context.ao_chain=&chain;
    context.ao=&output;
    // Source callback gets 120 content frames in a requested 480-frame block.
    // The reported last-output time is still 80ms in the future.
    int copied=ao_read_data(&output,nullptr,480,fake_now_us+80000);
    assert(copied==120 && !buffer.playing);
    double before=playing_audio_pts(&context);
    assert(std::abs(before-.32)<1e-12);
    context.audio_status=STATUS_EOF;
    double property=999;
    int unavailable=mp_property_audio_pts(&context,nullptr,0,&property);
    assert(unavailable==M_PROPERTY_UNAVAILABLE && property==999);
    // Ao-reset zeros the delay estimate before asynchronous driver Stop runs.
    ao_reset(&output);
    double after=playing_audio_pts(&context);
    assert(std::abs(after-.4)<1e-12);
    assert(reset_requested && !actual_stop_completed);
    // Speed belongs to the common formula; mapping raw frames as 1x is wrong.
    buffer.end_time_us=fake_now_us+80000;
    context.audio_speed=2;
    assert(std::abs(playing_audio_pts(&context)-.24)<1e-12);
    chain.last_out_pts=MP_NOPTS_VALUE;
    assert(playing_audio_pts(&context)==MP_NOPTS_VALUE);
    std::cout << "{\"upstream_counterexamples_passed\":5,"
              << "\"partial_block_buffer_playing\":false,"
              << "\"before_reset_audio_pts\":" << before << ","
              << "\"after_reset_helper_audio_pts\":" << after << ","
              << "\"eof_property_unavailable\":true,"
              << "\"driver_stop_only_requested\":true,"
              << "\"actual_audio_or_hardware_measured\":false}\n";
}
'''


def patch_draft(texts):
    patches = []
    audio = texts["player/audio.c"]
    anchor = "            // stops untimed AOs, stops pull AOs from streaming silence\n"
    require(audio.count(anchor) == 1, "EOF-reset source anchor changed")
    instrument = '''            // OMP DIAGNOSTIC ONLY: actual stock formula before AO reset.
            // This is not a replacement clock or a hardware-stop receipt.
            uint64_t omp_q0 = mp_raw_time_us();
            double omp_written = written_audio_pts(mpctx);
            double omp_delay = ao_get_delay(ao_c->ao);
            double omp_pts = omp_written == MP_NOPTS_VALUE ? MP_NOPTS_VALUE :
                             omp_written - mpctx->audio_speed * omp_delay;
            uint64_t omp_q1 = mp_raw_time_us();
            MP_WARN(mpctx, "OMP_TERMINAL phase=before_eof_reset ao=%p "
                    "pts=%.12f written=%.12f speed=%.9f delay=%.12f "
                    "raw_qpc_us_before=%llu raw_qpc_us_after=%llu\\n",
                    (void *)ao_c->ao, omp_pts, omp_written, mpctx->audio_speed,
                    omp_delay, (unsigned long long)omp_q0,
                    (unsigned long long)omp_q1);
'''
    updated = audio.replace(anchor, instrument + anchor)
    patches.extend(difflib.unified_diff(audio.splitlines(True), updated.splitlines(True),
                                      fromfile="a/player/audio.c", tofile="b/player/audio.c"))
    wasapi = texts["audio/out/ao_wasapi.c"]
    begin = "    MP_DBG(state, \"Thread Reset\\n\");\n    hr = IAudioClient_Stop(state->pAudioClient);\n"
    require(wasapi.count(begin) == 1, "WASAPI Stop anchor changed")
    stop = '''    MP_DBG(state, "Thread Reset\\n");
    uint64_t omp_before = mp_raw_time_us();
    hr = IAudioClient_Stop(state->pAudioClient);
    uint64_t omp_after = mp_raw_time_us();
    UINT64 omp_position = 0, omp_stamp = 0;
    HRESULT omp_clock_hr = IAudioClock_GetPosition(state->pAudioClock,
                                                  &omp_position, &omp_stamp);
    uint64_t omp_clock_after = mp_raw_time_us();
    // Stop freezes device position. Capture BEFORE Reset zeroes that position.
    // Reset also occurs on load/restart: this does not imply range completion.
    MP_WARN(ao, "OMP_TERMINAL phase=driver_stop ao=%p stop_hr=%ld "
            "clock_hr=%ld position=%llu clock_frequency=%llu "
            "clock_qpc_100ns=%llu stop_qpc_us_before=%llu "
            "stop_qpc_us_after=%llu clock_read_qpc_us_after=%llu\\n",
            (void *)ao, (long)hr, (long)omp_clock_hr,
            (unsigned long long)omp_position,
            (unsigned long long)state->clock_frequency,
            (unsigned long long)omp_stamp, (unsigned long long)omp_before,
            (unsigned long long)omp_after, (unsigned long long)omp_clock_after);
'''
    updated = wasapi.replace(begin, stop)
    patches.extend(difflib.unified_diff(wasapi.splitlines(True), updated.splitlines(True),
                                      fromfile="a/audio/out/ao_wasapi.c",
                                      tofile="b/audio/out/ao_wasapi.c"))
    return "".join(patches)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-cache", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    root = args.source_cache.resolve()
    output = args.output.resolve()
    require(not output.exists(), "Fresh output required; preserve prior proof")
    needed = ["player/audio.c", "player/command.c", "audio/out/buffer.c",
              "audio/out/ao_wasapi.c", "libmpv/client.h", "DOCS/man/input.rst"]
    manifest = json.loads((root / "source-manifest.json").read_text(encoding="utf8"))
    require(manifest["commit"] == COMMIT, "Wrong source commit")
    provenance = {row["path"]: row for row in manifest["files"]}
    for name in needed:
        require(digest(root / name) == provenance[name]["sha256"], name + " changed")
    for name, expected in PINNED.items():
        require(digest(root / name) == expected, name + " differs from pinned source")
    texts = {name: (root / name).read_text(encoding="utf8") for name in needed}
    buffer = texts["audio/out/buffer.c"]
    body = [function(buffer, "int ao_read_data("), function(buffer, "double ao_get_delay("),
            function(buffer, "void ao_reset(")]
    # C++ harness adaptation of a C compound literal; only the ignored EOF out
    # parameter storage changes. Bodies/formula/ordering otherwise stay upstream.
    body[0] = body[0].replace("&(bool){0}", "&dummy_eof")
    body += [function(texts["player/audio.c"], "double written_audio_pts("),
             function(texts["player/audio.c"], "double playing_audio_pts("),
             function(texts["player/command.c"], "static int mp_property_audio_pts(")]
    # C++ needs the explicit conversion that C permits from this API's void*.
    body[-1] = body[-1].replace("MPContext *mpctx = ctx;",
                               "MPContext *mpctx = static_cast<MPContext *>(ctx);")
    output.mkdir(parents=True, exist_ok=False)
    license_comment = buffer[:buffer.index("#include")]
    (output / "source_counterexample.cpp").write_text(
        license_comment + PRELUDE + "\n\n".join(body) + ORACLE,
        encoding="utf8", newline="\n")
    (output / "terminal-observation-diagnostic.patch").write_text(
        patch_draft(texts), encoding="utf8", newline="\n")
    report = {"scope": "source_extracted_controlled_AO_ports_no_real_audio",
              "created_at": datetime.now(timezone.utc).isoformat(), "commit": COMMIT,
              "sources": [provenance[name] for name in needed],
              "harness_sha256": digest(output / "source_counterexample.cpp"),
              "patch_sha256": digest(output / "terminal-observation-diagnostic.patch"),
              "full_mpv_patch_built": False, "product_modified": False,
              "note": "Patch is diagnostic-only draft. AO pointer lacks material/generation identity; no terminal API or v2 acceptance is provided."}
    (output / "source-provenance.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf8")
    print(json.dumps({"generated": str(output), "actual_audio_measured": False}))


if __name__ == "__main__":
    main()
