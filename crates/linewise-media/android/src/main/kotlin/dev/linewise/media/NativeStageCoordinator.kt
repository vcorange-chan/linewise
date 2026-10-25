package dev.linewise.media

import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean

/** Private platform transport types; no business rules or subtitle parsing. */
internal data class StageFile(val path: String, val sha256: String, val byteLen: Long)
/** Policy is opaque Rust JSON; Kotlin only verifies the referenced input file. */
internal data class StageAcoustic(val model: StageFile, val json: String)
internal sealed class StageOperation {
    data class Decode(val source: StageFile) : StageOperation()
    data class Transcribe(val pcm: StageFile, val model: StageFile, val language: String) : StageOperation()
    data class Align(val pcm: StageFile, val model: StageFile, val language: String,
                     val sentences: List<String>, val acoustic: StageAcoustic? = null,
                     val evaluation: String? = null, val originalRecordJson: String? = null) : StageOperation()
}
internal data class StagePermit(val keyJson: String, val outputPath: String, val operation: StageOperation,
                                val admissionGeneration: Long? = null)
internal data class StageArtifact(val path: String, val sha256: String, val byteLen: Long)
internal data class StageOutcome(
    val keyJson: String,
    val status: String,
    val artifact: StageArtifact?,
    val outcome: String,
    val code: String,
)
internal class StagePublicationFailure(val candidate: StageArtifact?, val code: String = "artifact_publication_failed") : Exception()
internal class StageOutputLimitExceeded : Exception()
internal class StageForegroundUnavailable : Exception()

internal fun interface StageWork {
    /** Mark exit only after actual platform/native cleanup and watcher join.
     * emit preserves a published artifact even if later cleanup fails. */
    fun execute(permit: StagePermit, cancelled: AtomicBoolean, emit: (StageArtifact) -> Unit, exited: () -> Unit)
}

/** The caller thread owns execution. There is no executor, callback into Rust,
 * future cancellation, or process/lifecycle ownership in this coordinator. */
internal class NativeStageCoordinator(
    private val work: StageWork,
    private val verifyArtifact: (StageArtifact) -> Boolean,
) {
    private class Slot {
        val cancelled = AtomicBoolean(false)
        var permit: StagePermit? = null
        var started = false
        var terminal: StageOutcome? = null
        val monitor = Object()
    }
    private val slots = mutableMapOf<String, Slot>()

    fun cancel(keyJson: String) {
        synchronized(slots) { slots.getOrPut(keyJson) { Slot() }.cancelled.set(true) }
    }
    fun cancelAll() { synchronized(slots) { slots.values.forEach { it.cancelled.set(true) } } }

    /** Rust calls this only after execute returned and its own watcher joined.
     * A released permit must never be executed again: durable authority is Rust. */
    fun release(keyJson: String) {
        synchronized(slots) {
            val slot = slots[keyJson] ?: return
            synchronized(slot.monitor) {
                check(!slot.started || slot.terminal != null) { "Native stage is still executing" }
                slots.remove(keyJson)
            }
        }
    }
    internal fun retainedCount(): Int = synchronized(slots) { slots.size }

    fun execute(permit: StagePermit): StageOutcome {
        var owner = false
        val slot = synchronized(slots) {
            val current = slots.getOrPut(permit.keyJson) { Slot() }
            synchronized(current.monitor) {
                if (current.permit != null && current.permit != permit) {
                    return StageOutcome(permit.keyJson, "unknown", null, "failed", "permit_conflict")
                }
                if (!current.started) {
                    current.permit = permit
                    current.started = true
                    owner = true
                }
            }
            current
        }
        if (!owner) return await(slot)
        val result = try { executeOwned(permit, slot.cancelled) }
        catch (_: Throwable) { StageOutcome(permit.keyJson, "unknown", null, "failed", "coordinator_unconfirmed") }
        synchronized(slot.monitor) { slot.terminal = result; slot.monitor.notifyAll() }
        return result
    }

    private fun await(slot: Slot): StageOutcome {
        var interrupted = false
        try {
            synchronized(slot.monitor) {
                while (slot.terminal == null) {
                    try { slot.monitor.wait() }
                    catch (_: InterruptedException) { interrupted = true }
                }
                return slot.terminal!!
            }
        } finally { if (interrupted) Thread.currentThread().interrupt() }
    }

    private fun executeOwned(permit: StagePermit, cancelled: AtomicBoolean): StageOutcome {
        if (cancelled.get()) return StageOutcome(permit.keyJson, "exited", null, "cancelled", "cancelled_before_start")
        var exitConfirmed = false
        var artifact: StageArtifact? = null
        var failure: Throwable? = null
        try {
            work.execute(permit, cancelled, { candidate ->
                check(artifact == null) { "Native artifact already published" }
                artifact = candidate
            }, { exitConfirmed = true })
        } catch (error: Throwable) {
            failure = error
            if (error is StagePublicationFailure && artifact == null) artifact = error.candidate
        }
        var invalidArtifact = false
        val verified = artifact?.takeIf { candidate ->
            val valid = candidate.path == permit.outputPath && candidate.byteLen > 0 &&
                candidate.sha256.matches(Regex("[0-9a-f]{64}")) &&
                try { verifyArtifact(candidate) } catch (_: Throwable) { false }
            invalidArtifact = !valid
            valid
        }
        val kind = when {
            failure is StagePublicationFailure -> "failed"
            failure is StageOutputLimitExceeded -> "failed"
            verified != null -> "artifact"
            cancelled.get() || failure is CancellationException -> "cancelled"
            else -> "failed"
        }
        val code = when {
            !exitConfirmed -> "cleanup_unconfirmed"
            invalidArtifact -> "artifact_verification_failed"
            failure is StagePublicationFailure -> failure.code
            failure is StageOutputLimitExceeded -> "raw_size_exceeded"
            failure is StageForegroundUnavailable -> "foreground_unavailable"
            verified != null -> "artifact_persisted"
            kind == "cancelled" -> "cancelled_after_exit"
            else -> "native_stage_failed"
        }
        return StageOutcome(permit.keyJson, if (exitConfirmed) "exited" else "unknown", verified, kind, code)
    }
}
