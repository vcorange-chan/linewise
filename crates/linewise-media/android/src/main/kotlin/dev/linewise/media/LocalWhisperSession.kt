package dev.linewise.media

import java.io.File
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/** Low-level synchronous platform IO only. No permit, cursor ACK, retry,
 * foreground-service admission, or default Activity/queue route is provided. */
internal class LocalWhisperSession private constructor(private val id: Long) : AutoCloseable {
    private val monitor = Any()
    private var closed = false
    private var closeAttempted = false
    private var loadAttempted = false
    private var loaded = false

    /** Called only after the shared Rust owner has durably bound the process.
     * Failure retains this object; its owner must still explicitly close it. */
    fun load(modelPath: String, pcmPath: String, language: String, sampleRate: Int,
             channels: Int, totalFrames: Long, resumeStartFrame: Long,
             cancelled: AtomicBoolean) = synchronized(monitor) {
        check(!closed && !closeAttempted && !loadAttempted)
        require(File(modelPath).isFile && File(pcmPath).isFile)
        require(language.matches(Regex("[a-z]{2,3}(-[A-Za-z]{2,4})?")))
        require(sampleRate in 8000..384000 && channels in 1..32 && totalFrames > 0)
        require(resumeStartFrame in 0 until totalFrames && resumeStartFrame % (sampleRate.toLong() * 30) == 0L)
        if (cancelled.get()) throw CancellationException("Local ASR cancelled")
        check(initialized)
        loadAttempted = true
        LocalSpeechCall.runValueWithLifecycle(cancelled, {
            openNative(id, File(modelPath).canonicalPath, File(pcmPath).canonicalPath,
                language.substringBefore('-'), Runtime.getRuntime().availableProcessors().coerceIn(1, 4),
                sampleRate, channels, totalFrames, resumeStartFrame)
        }, { cancelNative(id) }, {}, {})
        loaded = true
    }

    /** Returns exact raw bytes for one original-PCM [startFrame,endFrame) range.
     * onRaw must durably preserve them before caller-side semantic validation.
     * Joined per-call watchers do not imply that this session has been closed. */
    fun next(
        startFrame: Long, endFrame: Long, cancelled: AtomicBoolean,
        onRaw: (ByteArray) -> Unit,
    ): ByteArray = synchronized(monitor) {
        check(loaded && !closed && !closeAttempted)
        require(startFrame >= 0 && endFrame > startFrame)
        LocalSpeechCall.runValueWithLifecycle(cancelled,
            { nextNative(id, startFrame, endFrame) }, { cancelNative(id) }, onRaw, {})
    }

    /** Only this successful boundary frees model/PCM/native registry. The caller
     * must still join its own cancel forwarder before signing outer stop. */
    override fun close() = synchronized(monitor) {
        if (closed) return@synchronized
        closeAttempted = true
        if (loadAttempted) closeNative(id) // Exception means unknown cleanup, never successful stop.
        closed = true
    }

    companion object {
        private val nextId = AtomicLong(0)
        private val initialized by lazy { System.loadLibrary("linewise_whisper"); true }
        @JvmStatic private external fun openNative(
            id: Long, model: String, pcm: String, language: String, threads: Int,
            sampleRate: Int, channels: Int, totalFrames: Long, resumeStartFrame: Long,
        )
        @JvmStatic private external fun nextNative(id: Long, start: Long, end: Long): ByteArray
        @JvmStatic private external fun cancelNative(id: Long)
        @JvmStatic private external fun closeNative(id: Long)

        /** Idle ownership only: no library, PCM, model, inference, or download. */
        fun prepare(): LocalWhisperSession {
            val id = nextId.incrementAndGet()
            check(id > 0)
            return LocalWhisperSession(id)
        }
    }
}
