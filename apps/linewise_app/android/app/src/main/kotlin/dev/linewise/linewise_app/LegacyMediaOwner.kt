package dev.linewise.linewise_app

import android.os.Handler
import android.os.Looper
import dev.linewise.media.LocalMediaDecoder
import dev.linewise.media.LocalWhisper
import dev.linewise.media.NativeForegroundAdmission
import dev.linewise.media.NativePlatformOwner
import dev.linewise.media.NativeStageRunner
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/** Compatibility caller only. Survives Activity recreation; the new Rust route
 * never enters this executor. Both routes share the same native exclusion. */
internal object LegacyMediaOwner {
    private val worker = Executors.newSingleThreadExecutor()
    private val jobs = ConcurrentHashMap<String, AtomicBoolean>()
    private val main = Handler(Looper.getMainLooper())
    init { NativeForegroundAdmission.onRevoked { jobs.values.forEach { it.set(true) } } }
    fun cancel(id: String): Boolean = jobs[id]?.also { it.set(true) } != null
    fun decode(id: String, source: String, target: String, done: (Map<String, Any>?, String?) -> Unit) =
        execute(id, "decode_failed", done) { flag, exited ->
            LocalMediaDecoder.decodeWithLifecycle(source, target, flag, {}, exited).asMap()
        }
    fun transcribe(id: String, model: String, audio: String, language: String, response: String,
                   done: (Map<String, Any>?, String?) -> Unit) = execute(id, "speech_failed", done) { flag, exited ->
        // Preserve exact complete raw on the synchronous callback, including late cancel.
        var path: String? = null
        LocalWhisper.transcribeRawWithLifecycle(model, audio, language, flag,
            { bytes -> path = NativeStageRunner.publishRaw(bytes, response).path }, exited)
        mapOf("rawPath" to checkNotNull(path))
    }
    private fun execute(id: String, failureCode: String, done: (Map<String, Any>?, String?) -> Unit,
                        body: (AtomicBoolean, () -> Unit) -> Map<String, Any>) {
        val cancelled = AtomicBoolean(false)
        if (jobs.putIfAbsent(id, cancelled) != null) { done(null, "job_exists"); return }
        worker.execute {
            val key = "legacy:$id"
            var owned = false
            var exited = false
            try {
                check(NativeForegroundAdmission.current() != null) { "foreground_unavailable" }
                NativePlatformOwner.gate.acquire(key); owned = true
                val result = body(cancelled) { exited = true }
                main.post { done(result, null) }
            } catch (_: Throwable) {
                main.post { done(null, if (cancelled.get()) "cancelled" else failureCode) }
            } finally {
                // Legacy decoder/Whisper own and synchronously release their
                // resources/watchers. No Activity shutdownNow can detach them.
                if (owned && exited) NativePlatformOwner.gate.release(key)
                jobs.remove(id, cancelled)
            }
        }
    }
}
