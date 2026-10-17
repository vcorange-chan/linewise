package dev.linewise.media

import java.io.File
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/** Explicitly selected local model; no downloader and no network dependency. */
object LocalWhisper {
    private val nextJob = AtomicLong(0)
    private val initialized by lazy {
        try { System.loadLibrary("linewise_whisper") }
        catch (_: UnsatisfiedLinkError) { throw IllegalStateException("Local speech runtime is not installed") }
    }
    private external fun transcribeNative(model: String, audio: String, language: String, threads: Int, job: Long): ByteArray
    private external fun cancelNative(job: Long)

    /** Raw UTF-8 JSON bytes must be persisted before app-side semantic parsing. */
    fun transcribeRaw(modelPath: String, audioPath: String, language: String, cancelled: AtomicBoolean = AtomicBoolean(false)): ByteArray {
        return transcribeRawWithLifecycle(modelPath, audioPath, language, cancelled, {}, {})
    }

    internal fun transcribeRawWithLifecycle(
        modelPath: String, audioPath: String, language: String, cancelled: AtomicBoolean,
        onRaw: (ByteArray) -> Unit, onExited: () -> Unit,
    ): ByteArray {
        // Validation/load has no running native task. Confirm this explicit no-start
        // boundary, rather than guessing from a caught exception's Java class.
        var enteredCall = false
        try {
            require(File(modelPath).isFile && File(audioPath).isFile) { "Local model or PCM audio is unavailable" }
            require(language.matches(Regex("[a-z]{2,3}(-[A-Za-z]{2,4})?"))) { "Explicit language is required" }
            if (cancelled.get()) throw CancellationException("Local ASR cancelled")
            initialized
            val job = nextJob.incrementAndGet()
            enteredCall = true
            return LocalSpeechCall.runWithLifecycle(
                cancelled,
                { transcribeNative(File(modelPath).canonicalPath, File(audioPath).canonicalPath, language.substringBefore('-'), Runtime.getRuntime().availableProcessors().coerceIn(1, 4), job) },
                { cancelNative(job) },
                onRaw, onExited,
            )
        } finally { if (!enteredCall) onExited() }
    }
}
