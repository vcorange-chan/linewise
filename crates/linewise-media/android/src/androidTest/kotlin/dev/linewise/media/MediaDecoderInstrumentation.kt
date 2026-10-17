package dev.linewise.media

import android.app.Activity
import android.app.Instrumentation
import android.os.Bundle
import java.io.File
import java.io.RandomAccessFile
import java.security.MessageDigest
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean
import android.os.SystemClock
import org.json.JSONObject
import java.util.zip.ZipFile
import android.os.Build

/** Framework-only device test: no external test runner or network dependencies. */
class MediaDecoderInstrumentation : Instrumentation() {
    private var options = Bundle()
    override fun onCreate(arguments: Bundle?) { super.onCreate(arguments); options = arguments ?: Bundle(); start() }
    override fun onStart() {
        val result = Bundle()
        try {
            val directory = File(targetContext.filesDir, "media-proof").apply { mkdirs() }
            val source = File(directory, "local-video.mp4")
            context.assets.open("media-local-video.mp4").use { input -> source.outputStream().use { input.copyTo(it) } }
            val original = hash(source)
            val target = File(directory, "decoded.wav").apply { delete() }
            val report = LocalMediaDecoder.decode(source.path, target.path)
            check(report.sampleRateHz == 48000 && report.channels == 1) { "Decoded format differs" }
            check(report.durationMs in 950..1100 && report.frames > 0) { "Decoded timeline invalid" }
            check(report.fileSha256 == hash(target)) { "Decoded checksum differs" }
            check(original == hash(source)) { "Source video was modified" }
            check(target.length() == 44 + report.frames * 2) { "Decoded WAV length invalid" }
            check(runCatching { LocalMediaDecoder.decode(source.path, source.path) }.isFailure) { "Source overwrite accepted" }
            check(runCatching { LocalMediaDecoder.decode(source.path, target.path) }.isFailure) { "Artifact overwrite accepted" }
            val cancelled = File(directory, "cancelled.wav").apply { delete() }
            try {
                LocalMediaDecoder.decode(source.path, cancelled.path, AtomicBoolean(true))
                error("Cancellation was ignored")
            } catch (_: CancellationException) { check(!cancelled.exists()) }
            val offsetSource = File(directory, "offset-video.mp4")
            context.assets.open("media-offset-video.mp4").use { input -> offsetSource.outputStream().use { input.copyTo(it) } }
            val offsetTarget = File(directory, "offset-decoded.wav").apply { delete() }
            val offset = LocalMediaDecoder.decode(offsetSource.path, offsetTarget.path)
            check(offset.frames == 96000L && offset.durationMs == 2000L) { "Video audio offset changed container duration: $offset" }
            RandomAccessFile(offsetTarget, "r").use { file ->
                val silence = ByteArray(48000 * 2 * 400 / 1000)
                file.seek(44); file.readFully(silence)
                check(silence.all { it == 0.toByte() }) { "Initial audio offset was removed" }
                file.seek(44 + 48000 * 2 * 1600 / 1000); file.readFully(silence)
                check(silence.all { it == 0.toByte() }) { "Trailing video silence was removed" }
                file.seek(44 + 48000 * 2 * 700 / 1000); file.readFully(silence)
                check(silence.any { it != 0.toByte() }) { "Audio was replaced with silence" }
            }
            var asrProof = ""
            options.getString("model")?.let { model ->
                val audio = options.getString("audio") ?: error("ASR audio fixture path missing")
                val start = SystemClock.elapsedRealtime()
                val raw = LocalWhisper.transcribeRaw(model, audio, "en")
                val archive = File(directory, "asr-response.json").apply { writeBytes(raw) }
                val replay = JSONObject(archive.readText(Charsets.UTF_8))
                val segments = replay.getJSONArray("segments")
                check(segments.length() > 0) { "Local ASR returned no text" }
                var text = ""; var words = 0
                for (index in 0 until segments.length()) {
                    val segment = segments.getJSONObject(index)
                    text += segment.getString("text")
                    words += segment.getJSONArray("words").length()
                }
                val expected = "Hello. This is a local audio test. We keep every word on the same timeline."
                val normalize = { value: String -> value.lowercase().replace(Regex("[^a-z0-9]+"), " ").trim() }
                check(normalize(text) == normalize(expected) && words > 0) { "Local ASR fixture transcript or word evidence differs" }
                val jniHash = ZipFile(targetContext.applicationInfo.sourceDir).use { apk ->
                    val library = Build.SUPPORTED_ABIS.mapNotNull { apk.getEntry("lib/$it/liblinewise_whisper.so") }.firstOrNull()
                        ?: error("Installed JNI library missing")
                    val digest = MessageDigest.getInstance("SHA-256")
                    apk.getInputStream(library).use { input ->
                        val buffer = ByteArray(65536)
                        while (true) { val length = input.read(buffer); if (length < 0) break; digest.update(buffer, 0, length) }
                    }
                    digest.digest().joinToString("") { "%02x".format(it) }
                }
                asrProof = "LOCAL_WHISPER_ASR_OK elapsedMs=${SystemClock.elapsedRealtime() - start} words=$words jniSha256=$jniHash runtime=${replay.getJSONObject("runtime")}\n"
                val cancellation = AtomicBoolean(false)
                val stopper = Thread { Thread.sleep(250); cancellation.set(true) }.apply { start() }
                val cancelStart = SystemClock.elapsedRealtime()
                try {
                    LocalWhisper.transcribeRaw(model, audio, "en", cancellation)
                    error("Local ASR cancellation was ignored")
                } catch (_: CancellationException) {
                    check(cancellation.get())
                    check(SystemClock.elapsedRealtime() - cancelStart < 15_000) { "Local ASR did not release promptly" }
                } finally { stopper.join() }
                asrProof += "LOCAL_WHISPER_CANCEL_OK elapsedMs=${SystemClock.elapsedRealtime() - cancelStart}\n"
            }
            result.putString("stream", "MEDIA_DECODE_OK ${report.asMap()}\nartifact=${target.path}\n$asrProof")
            finish(Activity.RESULT_OK, result)
        } catch (failure: Throwable) {
            result.putString("stream", "MEDIA_DECODE_FAILED ${failure.javaClass.simpleName}: ${failure.message}\n")
            finish(Activity.RESULT_CANCELED, result)
        }
    }
    private fun hash(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().buffered().use { input ->
            val buffer = ByteArray(65536)
            while (true) { val size = input.read(buffer); if (size < 0) break; digest.update(buffer, 0, size) }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }
}
