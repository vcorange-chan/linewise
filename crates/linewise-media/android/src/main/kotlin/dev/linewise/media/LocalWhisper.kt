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
        require(File(modelPath).isFile && File(audioPath).isFile) { "Local model or PCM audio is unavailable" }
        require(language.matches(Regex("[a-z]{2,3}(-[A-Za-z]{2,4})?"))) { "Explicit language is required" }
        if (cancelled.get()) throw CancellationException("Local ASR cancelled")
        initialized
        val job = nextJob.incrementAndGet()
        val running = AtomicBoolean(true)
        val watcher = Thread {
            try {
                while (running.get()) {
                    if (cancelled.get()) cancelNative(job)
                    Thread.sleep(20)
                }
            } catch (_: InterruptedException) { /* task finished */ }
        }.apply { isDaemon = true; name = "linewise-asr-cancellation"; start() }
        try {
            val raw = transcribeNative(File(modelPath).canonicalPath, File(audioPath).canonicalPath, language.substringBefore('-'), Runtime.getRuntime().availableProcessors().coerceIn(1, 4), job)
            if (cancelled.get()) throw CancellationException("Local ASR cancelled")
            return raw
        } finally {
            running.set(false); watcher.interrupt(); watcher.join()
        }
    }
}
