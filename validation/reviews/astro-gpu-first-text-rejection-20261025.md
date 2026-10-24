# Astro GPU real course: first text request rejection

- Source GUI: 455a6ab; empty isolated workspace, normal import page.
- User-requested full AstroTutorial.mp4, GPU Whisper base-q5_1, DeepSeek deepseek-flash, Kimi kimi-k2.6, explicit Chinese translation.
- Parent request: 01a16ece-7098-76e6-89c7-3ae8d75f64c4.
- Fresh ASR completed: 154 durable chunks, 1372 cues, full 4607675 ms. Runtime frozen whisper_cpp_cuda_v1; observed CUDA GPU activity.
- First grouping rejected HTTP 400 invalid_request_error: JSON mode requires the prompt to contain the word JSON. New v2 prompt omitted that word despite showing a JSON object. No model output was returned; not a grouping coverage or model quality failure.
- Fix adds explicit JSON instruction in the shared v2 prompt, not vendor-specific code. Actual outgoing-wire regression asserts json_object plus JSON keyword for both prompt versions; v1 exact wire instructions remain unchanged.
- Targeted HTTP-enabled test: 1 passed. Earlier command without feature http ran zero tests and is not acceptance evidence. Strict HTTP-enabled Clippy passed.
- Existing task and all ASR evidence retained. Normal close succeeded. Next: rebuilt GUI and explicit same-task text retry; no ASR rerun. No completed course claimed yet.
