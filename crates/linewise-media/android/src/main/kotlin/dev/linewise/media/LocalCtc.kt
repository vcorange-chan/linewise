package dev.linewise.media

import java.io.File
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import org.json.JSONArray

/** Only JNI transport. The shared Rust runtime owns DSP/alignment and one ORT
 * session; Kotlin owns the existing synchronous call/watcher lifecycle. */
object LocalCtc {
    private val nextJob = AtomicLong(0)
    private val initialized by lazy { System.loadLibrary("linewise_ffi"); true }
    data class RuntimeLibrary(val path: String, val sha256: String)
    @Volatile private var runtimeResolver: (() -> RuntimeLibrary)? = null

    @JvmStatic private external fun inspectNative(path: String): Boolean
    @JvmStatic private external fun alignNative(job: Long, runtime: String, model: String,
        modelSha256: String, pcm: String, language: String, sentencesJson: String,
        acousticJson: String, ctcEvidencePath: String): ByteArray
    @JvmStatic private external fun alignCompleteWordsNative(job: Long, runtime: String, model: String,
        modelSha256: String, pcm: String, language: String, sentencesJson: String,
        acousticJson: String, ctcEvidencePath: String, recordJson: String): ByteArray
    @JvmStatic private external fun cancelNative(job: Long)
    @JvmStatic private external fun releaseNative(job: Long, invoked: Boolean)
    @JvmStatic private external fun bindRuntimeNative(path: String, sha256: String)

    /** Called from the process engine's application context. No model or ORT
     * initialization; runtime location never comes from user settings. */
    fun configureRuntime(resolver: () -> RuntimeLibrary) { runtimeResolver = resolver }

    /** Bounded file/protobuf inspection only; this does not load ORT/session. */
    fun inspectModel(path: String): Boolean = try {
        check(initialized)
        inspectNative(path)
    } catch (_: Throwable) { false }

    internal interface NativeCalls {
        fun align(job: Long, runtime: String, model: String, modelSha256: String,
                  pcm: String, language: String, sentencesJson: String,
                  acousticJson: String, ctcEvidencePath: String): ByteArray
        fun alignCompleteWords(job: Long, runtime: String, model: String, modelSha256: String,
                  pcm: String, language: String, sentencesJson: String,
                  acousticJson: String, ctcEvidencePath: String, recordJson: String): ByteArray =
            error("ctc_complete_words_transport_unavailable")
        fun cancel(job: Long)
        fun release(job: Long, invoked: Boolean)
    }
    private val nativeCalls = object : NativeCalls {
        override fun align(job: Long, runtime: String, model: String, modelSha256: String,
                           pcm: String, language: String, sentencesJson: String,
                           acousticJson: String, ctcEvidencePath: String): ByteArray =
            alignNative(job, runtime, model, modelSha256, pcm, language, sentencesJson,
                acousticJson, ctcEvidencePath)
        override fun alignCompleteWords(job: Long, runtime: String, model: String, modelSha256: String,
                           pcm: String, language: String, sentencesJson: String,
                           acousticJson: String, ctcEvidencePath: String, recordJson: String): ByteArray =
            alignCompleteWordsNative(job, runtime, model, modelSha256, pcm, language,
                sentencesJson, acousticJson, ctcEvidencePath, recordJson)
        override fun cancel(job: Long) = cancelNative(job)
        override fun release(job: Long, invoked: Boolean) = releaseNative(job, invoked)
    }

    internal fun alignRawWithLifecycle(model: StageFile, pcm: StageFile,
        language: String, sentences: List<String>, cancelled: AtomicBoolean,
        onRaw: (ByteArray) -> Unit, onExited: () -> Unit,
        acousticJson: String = "", ctcEvidencePath: String = "",
        evaluation: String? = null, recordJson: String? = null,
    ): ByteArray {
        var enteredLifecycle = false
        try {
            require(File(model.path).isFile && File(pcm.path).isFile)
            if (cancelled.get()) throw CancellationException("Local alignment cancelled")
            check(initialized)
            val runtime = checkNotNull(runtimeResolver) { "ctc_runtime_unavailable" }.invoke()
            bindRuntimeNative(runtime.path, runtime.sha256)
            val job = nextJob.incrementAndGet()
            check(job > 0) { "ctc_job_id_exhausted" }
            enteredLifecycle = true
            return invokeWithLifecycle(job, runtime.path, model, pcm, language,
                JSONArray(sentences).toString(), cancelled, onRaw, onExited, nativeCalls,
                acousticJson, ctcEvidencePath, evaluation, recordJson)
        } finally { if (!enteredLifecycle) onExited() }
    }

    /** Injectable native calls allow JVM controls without loading a library.
     * release runs once AFTER LocalSpeechCall joins its cancellation watcher.
     * A returned JNI exception never suffices: release must confirm Rust's slot
     * actually returned or that this wrapper never invoked its native body. */
    internal fun invokeWithLifecycle(job: Long, runtime: String, model: StageFile,
        pcm: StageFile, language: String, sentencesJson: String, cancelled: AtomicBoolean,
        onRaw: (ByteArray) -> Unit, onExited: () -> Unit, native: NativeCalls,
        acousticJson: String = "", ctcEvidencePath: String = "",
        evaluation: String? = null, recordJson: String? = null,
    ): ByteArray {
        var invoked = false
        return LocalSpeechCall.runWithLifecycle(cancelled, {
            require(evaluation == null && recordJson == null ||
                evaluation in setOf("complete_words_v1", "sentence_boundaries_v2", "acoustic_only_v1") && !recordJson.isNullOrEmpty()) { "ctc_invalid_complete_transport" }
            invoked = true
            if (evaluation == null) {
                native.align(job, runtime, model.path, model.sha256, pcm.path, language, sentencesJson,
                    acousticJson, ctcEvidencePath)
            } else {
                native.alignCompleteWords(job, runtime, model.path, model.sha256, pcm.path, language, sentencesJson,
                    acousticJson, ctcEvidencePath, checkNotNull(recordJson))
            }
        }, { native.cancel(job) }, onRaw, {
            native.release(job, invoked)
            onExited()
        })
    }
}
