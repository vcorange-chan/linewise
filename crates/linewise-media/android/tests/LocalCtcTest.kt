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
) : LocalCtc.NativeCalls {
    val entered = AtomicInteger()
    val releases = AtomicInteger()
    override fun align(job: Long, runtime: String, model: String, modelSha256: String,
        pcm: String, language: String, sentencesJson: String): ByteArray {
        check(runtime == "controlled-runtime" && modelSha256 == "a".repeat(64))
        check(language == "en-US" && JSONArray(sentencesJson).getString(0) == "Original text.")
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
        check(parsed.sentences == sentences && parsed.language == "en-US")
        println("LOCAL_CTC_COORDINATION_OK cases=7 no_models=true no_ort=true")
    } finally { directory.deleteRecursively() }
}
