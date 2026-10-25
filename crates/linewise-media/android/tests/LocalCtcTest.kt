package dev.linewise.media

import org.json.JSONArray
import org.json.JSONObject
import java.nio.file.Files
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

private fun waitFor(latch: CountDownLatch) { check(latch.await(5, TimeUnit.SECONDS)) }
private val model = StageFile("declared-model-not-loaded", "a".repeat(64), 1)
private val pcm = StageFile("declared-pcm-not-read", "b".repeat(64), 1)
private val raw = "{\"status\":\"failed\",\"subtitle\":null,\"reason\":\"controlled 👩‍💻\"}".toByteArray()

private class Calls(
    val body: (Long) -> ByteArray,
    val cancellation: (Long) -> Unit = {},
    val cleanup: (Long, Boolean) -> Unit = { _, _ -> },
    val acousticJson: String = "",
    val ctcEvidencePath: String = "",
) : LocalCtc.NativeCalls {
    val entered = AtomicInteger()
    val releases = AtomicInteger()
    override fun align(job: Long, runtime: String, model: String, modelSha256: String,
        pcm: String, language: String, sentencesJson: String,
        acousticJson: String, ctcEvidencePath: String): ByteArray {
        check(runtime == "controlled-runtime" && modelSha256 == "a".repeat(64))
        check(language == "en-US" && JSONArray(sentencesJson).getString(0) == "Original text.")
        check(acousticJson == this.acousticJson && ctcEvidencePath == this.ctcEvidencePath)
        entered.incrementAndGet()
        return body(job)
    }
    override fun cancel(job: Long) = cancellation(job)
    override fun release(job: Long, invoked: Boolean) { releases.incrementAndGet(); cleanup(job, invoked) }
}
private fun invoke(job: Long, flag: AtomicBoolean, calls: Calls,
    onRaw: (ByteArray) -> Unit = {}, onExited: () -> Unit = {},
): ByteArray = LocalCtc.invokeWithLifecycle(job, "controlled-runtime", model, pcm,
    "en-US", "[\"Original text.\"]", flag, onRaw, onExited, calls)

fun main() {
    val directory = Files.createTempDirectory("linewise-local-ctc-").toFile()
    try {
        // No body entered: release can only acknowledge that explicit boundary.
        var exited = false
        val pre = Calls({ error("unexpected body") }, cleanup = { _, invoked -> check(!invoked) })
        check(runCatching { invoke(1, AtomicBoolean(true), pre, onExited = { exited = true }) }.isFailure)
        check(pre.entered.get() == 0 && pre.releases.get() == 1 && exited)

        // A complete raw response wins late cancellation and is preserved first.
        val flag = AtomicBoolean(false)
        val cancelled = CountDownLatch(1)
        val published = java.io.File(directory, "complete.json")
        var rawSaved = false
        val late = Calls({ job ->
            check(job == 2L); flag.set(true); waitFor(cancelled); raw
        }, { cancelled.countDown() }, { _, invoked ->
            check(invoked && rawSaved && published.readBytes().contentEquals(raw))
        })
        exited = false
        check(invoke(2, flag, late, { bytes ->
            published.outputStream().use { it.write(bytes); it.fd.sync() }; rawSaved = true
            check(!exited)
        }, { exited = true }).contentEquals(raw))
        check(exited && late.releases.get() == 1 && late.entered.get() == 1)

        // Watcher still in its cancel callback: raw may be saved, exit may not.
        val joinedFlag = AtomicBoolean(false)
        val watcherEntered = CountDownLatch(1)
        val releaseWatcher = CountDownLatch(1)
        val saved = CountDownLatch(1)
        val joinedExited = AtomicBoolean(false)
        val thrown = AtomicReference<Throwable?>()
        val join = Calls({
            joinedFlag.set(true); waitFor(watcherEntered); raw
        }, {
            watcherEntered.countDown()
            while (true) {
                try { waitFor(releaseWatcher); break } catch (_: InterruptedException) { }
            }
        }, { _, invoked -> check(invoked && saved.count == 0L) })
        val owner = Thread {
            try { invoke(3, joinedFlag, join, { saved.countDown() }, { joinedExited.set(true) }) }
            catch (failure: Throwable) { thrown.set(failure) }
        }.apply { start() }
        waitFor(saved)
        check(owner.isAlive && !joinedExited.get() && join.releases.get() == 0)
        releaseWatcher.countDown(); owner.join(5000)
        check(!owner.isAlive && thrown.get() == null && joinedExited.get() && join.releases.get() == 1)

        // Unknown native cleanup cannot become exit merely because JNI returned.
        exited = false
        val unknown = Calls({ raw }, cleanup = { _, _ -> error("ctc_exit_unconfirmed") })
        check(runCatching { invoke(4, AtomicBoolean(false), unknown, onExited = { exited = true }) }.isFailure)
        check(!exited && unknown.releases.get() == 1)

        // Failed publication still joins and releases the actual synchronous call.
        exited = false
        val failedPublish = Calls({ raw })
        check(runCatching { invoke(5, AtomicBoolean(false), failedPublish, { error("disk") }, { exited = true }) }.isFailure)
        check(exited && failedPublish.releases.get() == 1)

        // Native failure may confirm resource return only through releaseNative.
        exited = false
        val failedBody = Calls({ error("stable_native_error") }, cleanup = { _, invoked -> check(invoked) })
        check(runCatching { invoke(6, AtomicBoolean(false), failedBody, onExited = { exited = true }) }.isFailure)
        check(exited && failedBody.releases.get() == 1)

        // Optional acoustic policy remains opaque transport inside the SAME
        // synchronous call and lifecycle. No Kotlin time or VAD calculation.
        val acousticJson = "{\"model\":{\"path\":\"声学.onnx\"},\"policy\":{\"preferred_padding_ms\":100}}"
        val acoustic = Calls({ raw }, acousticJson = acousticJson, ctcEvidencePath = "owned/ctc.json")
        check(LocalCtc.invokeWithLifecycle(7, "controlled-runtime", model, pcm, "en-US",
            "[\"Original text.\"]", AtomicBoolean(false), {}, {}, acoustic,
            acousticJson, "owned/ctc.json").contentEquals(raw))
        check(acoustic.entered.get() == 1 && acoustic.releases.get() == 1)

        // New operation is only transport; preserve every original sentence byte.
        val key = "{\"stage_id\":\"s\",\"request_hash\":\"h\"}"
        val file = JSONObject().put("path", "source").put("sha256", "a".repeat(64)).put("byte_len", 1)
        val sentences = listOf("  Hello 👩‍💻!\r\n", "Don’t rewrite.")
        val wrapper = JSONObject().put("version", 1).put("stage_key_json", key).put("record", JSONObject()
            .put("key", JSONObject(key)).put("output_path", "owned/result.json").put("request", JSONObject()
                .put("stage_id", "s").put("request_hash", "h").put("operation", JSONObject()
                    .put("kind", "align").put("pcm", file).put("model", file)
                    .put("language", "en-US").put("sentences", JSONArray(sentences)))))
        val parsed = NativeStageWire.permit(wrapper.toString()).operation as StageOperation.Align
        check(parsed.sentences == sentences && parsed.language == "en-US" && parsed.acoustic == null)
        check(parsed.evaluation == null && parsed.originalRecordJson == null)
        check(NativeStageWire.permit(wrapper.toString()).outputPath == "owned/result.json")
        val policy = JSONObject().put("preferred_padding_ms", 100)
        wrapper.getJSONObject("record").getJSONObject("request").getJSONObject("operation")
            .put("acoustic", JSONObject().put("model", file).put("policy", policy))
        val refined = NativeStageWire.permit(wrapper.toString()).operation as StageOperation.Align
        check(refined.sentences == sentences && refined.acoustic?.model?.path == "source")
        check(JSONObject(refined.acoustic!!.json).getJSONObject("policy").getInt("preferred_padding_ms") == 100)
        // Explicit full words carries the original Rust record, never a new
        // Kotlin-generated stage identity. None above still uses old transport.
        wrapper.getJSONObject("record").getJSONObject("request").getJSONObject("operation")
            .put("evaluation", "complete_words_v1")
        val evaluated = NativeStageWire.permit(wrapper.toString()).operation as StageOperation.Align
        check(evaluated.evaluation == "complete_words_v1")
        check(JSONObject(evaluated.originalRecordJson!!).getJSONObject("key").getString("request_hash") == "h")
        check(JSONObject(evaluated.originalRecordJson!!).getString("output_path") == "owned/result.json")
        wrapper.getJSONObject("record").getJSONObject("request").getJSONObject("operation")
            .put("evaluation", "unknown_future")
        check(runCatching { NativeStageWire.permit(wrapper.toString()) }.isFailure)

        val completeEntered = AtomicInteger()
        val completeReleased = AtomicInteger()
        var completeSaved = false
        var completeExited = false
        val originalRecord = "{\"key\":{\"request_hash\":\"original-key\"}}"
        val complete = object : LocalCtc.NativeCalls {
            override fun align(job: Long, runtime: String, model: String, modelSha256: String,
                pcm: String, language: String, sentencesJson: String,
                acousticJson: String, ctcEvidencePath: String): ByteArray = error("legacy align must not run")
            override fun alignCompleteWords(job: Long, runtime: String, model: String, modelSha256: String,
                pcm: String, language: String, sentencesJson: String,
                acousticJson: String, ctcEvidencePath: String, recordJson: String): ByteArray {
                check(job == 8L && recordJson == originalRecord)
                check(language == "en-US" && JSONArray(sentencesJson).getString(0) == "Original text.")
                completeEntered.incrementAndGet(); return raw
            }
            override fun cancel(job: Long) {}
            override fun release(job: Long, invoked: Boolean) {
                check(invoked && completeSaved && !completeExited); completeReleased.incrementAndGet()
            }
        }
        check(LocalCtc.invokeWithLifecycle(8, "controlled-runtime", model, pcm, "en-US",
            "[\"Original text.\"]", AtomicBoolean(false), { completeSaved = true }, { completeExited = true }, complete,
            evaluation = "complete_words_v1", recordJson = originalRecord).contentEquals(raw))
        check(completeEntered.get() == 1 && completeReleased.get() == 1 && completeExited)

        // Unknown eval does not enter either native body; a no-start release is
        // still needed before lifecycle can claim exit.
        var invalidExited = false
        val invalid = Calls({ error("no native body") }, cleanup = { _, invoked -> check(!invoked) })
        check(runCatching { LocalCtc.invokeWithLifecycle(9, "controlled-runtime", model, pcm, "en-US",
            "[\"Original text.\"]", AtomicBoolean(false), {}, { invalidExited = true }, invalid,
            evaluation = "unknown_future", recordJson = originalRecord) }.isFailure)
        check(invalid.entered.get() == 0 && invalid.releases.get() == 1 && invalidExited)
        println("LOCAL_CTC_COORDINATION_OK cases=12 no_models=true no_ort=true")
    } finally { directory.deleteRecursively() }
}
