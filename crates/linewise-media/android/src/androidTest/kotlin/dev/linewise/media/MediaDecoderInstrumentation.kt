package dev.linewise.media

import android.app.Activity
import android.app.Instrumentation
import android.os.Bundle
import java.io.File
import java.security.MessageDigest
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean

/** Framework-only device test: no external test runner or network dependencies. */
class MediaDecoderInstrumentation : Instrumentation() {
    override fun onCreate(arguments: Bundle?) { super.onCreate(arguments); start() }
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
            result.putString("stream", "MEDIA_DECODE_OK ${report.asMap()}\nartifact=${target.path}\n")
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
