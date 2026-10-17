// Same actual adapter and pinned public ABI as the legacy regression.
#define main legacy_fixture_main
#include "native_chunk_response.cpp"
#undef main

void require(bool condition) { if (!condition) throw std::runtime_error("Session invariant failed"); }
template <class F> void refuses(F action) {
    bool failed = false; try { action(); } catch (const std::exception &) { failed = true; }
    require(failed);
}
int main(int argc, char **argv) {
    if (argc != 5) return 2;
    const std::string one = argv[1], two = argv[2], stereo = argv[3], output = argv[4];
    int cases = 0;
    auto save = [&](const char *name, const std::string &raw) {
        std::ofstream file(output + "/" + name + ".json", std::ios::binary); file << raw; require(file.good());
    };
    auto open = [&](jlong id, const std::string &path, uint32_t rate, uint16_t channels, uint64_t frames, uint64_t resume) {
        open_chunk_session(id, "explicit-fake-model", path, "en", 1, rate, channels, frames, resume);
    };
    try {
        fixture::reset({}); open(1, two, 16000, 1, 496000, 0);
        require(fixture::loaded == 1 && fixture::calls == 0 && fixture::freed == 0); ++cases;
        save("session_first", next_chunk_session(1, 0, 480000));
        require(fixture::calls == 1 && fixture::loaded == 1 && fixture::freed == 0 && fixture::independent); ++cases;
        refuses([&] { next_chunk_session(1, 0, 480000); }); require(fixture::calls == 1); ++cases;
        save("session_last", next_chunk_session(1, 480000, 496000));
        require(fixture::calls == 2 && fixture::loaded == 1 && fixture::freed == 0); ++cases;
        close_chunk_session(1); require(fixture::freed == 1 && sessions.empty()); ++cases;
        close_chunk_session(1); require(fixture::freed == 1); ++cases;

        fixture::reset({}); open(2, two, 16000, 1, 496000, 480000);
        save("session_resume", next_chunk_session(2, 480000, 496000));
        require(fixture::calls == 1 && fixture::loaded == 1); close_chunk_session(2); ++cases;
        fixture::reset({});
        refuses([&] { open(3, two, 16000, 1, 496000, 1); }); require(fixture::loaded == 0 && sessions.size() == 1);
        close_chunk_session(3); require(sessions.empty()); ++cases;
        refuses([&] { open(3, two, 44100, 1, 496000, 0); }); require(fixture::loaded == 0 && sessions.size() == 1);
        close_chunk_session(3); require(sessions.empty()); ++cases;
        open(3, two, 16000, 1, 496000, 0);
        refuses([&] { open(3, two, 16000, 1, 496000, 0); }); require(fixture::loaded == 1); ++cases;
        refuses([&] { next_chunk_session(3, 480000, 496000); }); require(fixture::calls == 0); ++cases;
        refuses([&] { next_chunk_session(3, 0, 479999); }); require(fixture::calls == 0); ++cases;
        { auto slot = session_slot(3); std::lock_guard<std::mutex> lock(slot->mutex);
          refuses([&] { next_chunk_session(3, 0, 480000); }); require(fixture::calls == 0); }
        close_chunk_session(3); ++cases;

        fixture::Scenario scenario; scenario.abort_on = 1; scenario.abort_returns_zero = true;
        fixture::reset(scenario); open(4, one, 16000, 1, 16000, 0);
        // Controlled backend forwards cancellation to the session's real flag.
        fixture::cancelled = session_slot(4)->cancelled;
        refuses([&] { next_chunk_session(4, 0, 16000); }); require(fixture::calls == 1);
        refuses([&] { next_chunk_session(4, 0, 16000); }); require(fixture::calls == 1);
        close_chunk_session(4); require(fixture::freed == 1); ++cases;

        scenario = {}; scenario.cancel_after_full = 1; fixture::reset(scenario);
        open(5, one, 16000, 1, 16000, 0); fixture::cancelled = session_slot(5)->cancelled;
        save("session_late_cancel", next_chunk_session(5, 0, 16000));
        close_chunk_session(5); require(fixture::freed == 1); ++cases;

        fixture::reset({}); open(6, stereo, 44100, 2, 1367100, 1323000);
        save("session_stereo_resume", next_chunk_session(6, 1323000, 1367100));
        require(fixture::calls == 1 && fixture::sample_count == 16000 && std::abs(fixture::first_sample - 0.5f) < 0.0001f);
        close_chunk_session(6); ++cases;

        scenario = {}; scenario.word_end = 0; fixture::reset(scenario);
        open(7, one, 16000, 1, 16000, 0); save("session_invalid_interval", next_chunk_session(7, 0, 16000));
        close_chunk_session(7); ++cases;
        scenario = {}; scenario.token_count = 2; fixture::reset(scenario);
        open(8, one, 16000, 1, 16000, 0); save("session_overlap", next_chunk_session(8, 0, 16000));
        close_chunk_session(8); ++cases;
        scenario = {}; scenario.text_mismatch = true; fixture::reset(scenario);
        open(9, one, 16000, 1, 16000, 0); save("session_text_mismatch", next_chunk_session(9, 0, 16000));
        close_chunk_session(9); ++cases;

        scenario = {}; scenario.model_failure = true; fixture::reset(scenario);
        refuses([&] { open(10, one, 16000, 1, 16000, 0); });
        require(sessions.size() == 1 && fixture::calls == 0);
        close_chunk_session(10); require(sessions.empty()); ++cases;
        scenario = {}; scenario.fail_on = 1; fixture::reset(scenario);
        open(11, one, 16000, 1, 16000, 0);
        refuses([&] { next_chunk_session(11, 0, 16000); }); require(fixture::calls == 1);
        refuses([&] { next_chunk_session(11, 0, 16000); }); require(fixture::calls == 1);
        close_chunk_session(11); require(sessions.empty() && fixture::freed == 1); ++cases;
        require(cases == 21);
        std::cout << "NATIVE_SESSION_OK cases=21 models_run=0 registry_empty=true\n";
        return 0;
    } catch (const std::exception &error) { std::cerr << "NATIVE_SESSION_FAILED " << error.what() << '\n'; return 1; }
}
