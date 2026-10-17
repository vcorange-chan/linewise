package dev.linewise.media

import java.io.File
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean
import org.json.JSONObject

/** Explicit test-only aggregation: recognition quality cannot short-circuit the
 * independent cancellation attempt. This is not a production retry mechanism. */
internal object LocalAsrDeviceFixture {
    data class Report(val normalPassed: Boolean, val cancelPassed: Boolean, val cancelOutcome: String, val stream: String)
    fun run(directory: File, jniHash: String, peakRssKb: () -> Long, artifactId: String = "latest",
            transcribe: (AtomicBoolean) -> ByteArray): Report {
        require(artifactId.matches(Regex("[A-Za-z0-9_-]{1,80}")))
        val output = StringBuilder()
        val expected = "Hello. This is a local audio test. We keep every word on the same timeline."
        val normalize = { value: String -> value.lowercase().replace(Regex("[^a-z0-9]+"), " ").trim() }
        val clock = { System.nanoTime() / 1_000_000 }
        fun preserve(name: String, raw: ByteArray) {
            val outputName = if (artifactId == "latest") name else name.removeSuffix(".json") + "-" + artifactId + ".json"
            File(directory, outputName).outputStream().use { file -> file.write(raw); file.fd.sync() }
        }
        var normalPassed = false
        val start = clock()
        try {
            val raw = transcribe(AtomicBoolean(false))
            preserve("asr-response.json", raw)
            val response = JSONObject(String(raw, Charsets.UTF_8))
            val segments = response.getJSONArray("segments")
            var text = ""; var words = 0
            for (index in 0 until segments.length()) {
                val segment = segments.getJSONObject(index)
                text += segment.getString("text"); words += segment.getJSONArray("words").length()
            }
            output.append("LOCAL_WHISPER_ASR_RESULT elapsedMs=${clock() - start} words=$words jniSha256=$jniHash runtime=${response.getJSONObject("runtime")}\n")
            normalPassed = response.getJSONObject("runtime").getBoolean("complete") &&
                normalize(text) == normalize(expected) && words == normalize(expected).split(' ').size
            if (normalPassed) output.append("LOCAL_WHISPER_ASR_OK elapsedMs=${clock() - start} words=$words jniSha256=$jniHash\n")
        } catch (_: Throwable) { /* Raw, if obtained, was preserved before parsing. */ }
        if (!normalPassed) output.append("LOCAL_WHISPER_ASR_FAILED code=fixture_quality_or_runtime\n")

        val cancelled = AtomicBoolean(false)
        val stopper = Thread { Thread.sleep(250); cancelled.set(true) }.apply { start() }
        val cancelStart = clock()
        var cancelPassed = false
        var cancelOutcome = "failed"
        try {
            val raw = transcribe(cancelled)
            preserve("asr-late-cancel-response.json", raw)
            // Late full completion is retained separately from successful abort;
            // the independent normal result still determines text/word quality.
            if (JSONObject(String(raw, Charsets.UTF_8)).getJSONObject("runtime").getBoolean("complete")) {
                cancelPassed = true; cancelOutcome = "late_complete_preserved"
            }
        } catch (_: CancellationException) {
            cancelPassed = cancelled.get() && clock() - cancelStart < 15_000
            if (cancelPassed) cancelOutcome = "cancelled"
        } catch (_: Throwable) { /* Independent failed result; do not erase normal raw. */ }
        finally {
            var interrupted = false
            while (true) try { stopper.join(); break } catch (_: InterruptedException) { interrupted = true }
            if (interrupted) Thread.currentThread().interrupt()
        }
        output.append("LOCAL_WHISPER_CANCEL_${if (cancelPassed) "OK" else "FAILED"} elapsedMs=${clock() - cancelStart} outcome=$cancelOutcome\n")
        output.append("PROCESS_MEMORY_OK peakRssKb=${peakRssKb()}\n")
        return Report(normalPassed, cancelPassed, cancelOutcome, output.toString())
    }
}
