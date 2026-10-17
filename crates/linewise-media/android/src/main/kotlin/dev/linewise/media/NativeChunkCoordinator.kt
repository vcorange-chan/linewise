package dev.linewise.media

import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean

/** App-wide platform exclusion. It contains no queue, retry or dispatch policy. */
internal class NativeWorkGate {
    private var owner: String? = null
    @Synchronized fun acquire(key: String) { check(owner == null); owner = key }
    @Synchronized fun release(key: String) { check(owner == key); owner = null }
    @Synchronized fun isBusy(): Boolean = owner != null
}

internal data class ChunkWindow(val index: Long, val start: Long, val end: Long)
internal data class ChunkPermit(
    val key: String, val fingerprint: String, val planId: String,
    val pcm: StageFile, val model: StageFile, val language: String,
    val sampleRate: Int, val channels: Int, val totalFrames: Long, val resume: Long,
)
internal data class ChunkReply(
    val key: String, val status: String, val code: String,
    val artifact: StageArtifact? = null, val processesJson: String? = null,
)
internal interface ChunkPlatformSession {
    fun load(permit: ChunkPermit, cancelled: AtomicBoolean)
    fun next(window: ChunkWindow, cancelled: AtomicBoolean, onRaw: (ByteArray) -> Unit)
    fun close()
}

/** Synchronous, Activity-independent owner. Every native call stays on its
 * invoking Rust worker stack; only cancellation notifications cross threads. */
internal class NativeChunkCoordinator(
    private val admission: () -> Long?,
    private val processIdentity: () -> String,
    private val prepareSession: () -> ChunkPlatformSession,
    private val publish: (ChunkPermit, ChunkWindow, String, ByteArray) -> StageArtifact,
    private val gate: NativeWorkGate,
    private val onNextStart: (ChunkPermit, ChunkWindow) -> Unit = { _, _ -> },
) {
    private class Slot {
        val monitor = Object()
        val cancelled = AtomicBoolean(false)
        var declared = false
        var permit: ChunkPermit? = null
        var prepared: ChunkReply? = null
        var generation: Long? = null
        var session: ChunkPlatformSession? = null
        var exclusive = false
        var loadResult: ChunkReply? = null
        var expected = 0L
        val calls = mutableMapOf<ChunkWindow, Pair<String, ChunkReply>>()
        var closeAttempted = false
        var closed = false
    }
    private val slots = mutableMapOf<String, Slot>()
    fun begin(key: String) { synchronized(slots) { slots.getOrPut(key) { Slot() }.declared = true } }
    fun cancel(key: String) { synchronized(slots) { slots.getOrPut(key) { Slot() }.cancelled.set(true) } }
    fun cancelAll() { synchronized(slots) { slots.values.forEach { it.cancelled.set(true) } } }
    private fun slot(key: String): Slot = synchronized(slots) {
        slots[key]?.takeIf { it.declared } ?: error("chunk_gate_unknown")
    }
    private fun admitted(slot: Slot): Boolean = slot.generation != null && admission() == slot.generation
    private fun failed(key: String, code: String) = ChunkReply(key, "failed", code)

    fun prepare(permit: ChunkPermit): ChunkReply {
        val slot = slot(permit.key)
        synchronized(slot.monitor) {
            if (slot.permit != null && slot.permit != permit) return failed(permit.key, "chunk_permit_conflict")
            slot.prepared?.let { return it }
            check(!slot.closeAttempted) { "chunk_gate_closed" }
            slot.permit = permit
            slot.expected = permit.resume
            val result = try {
                if (slot.cancelled.get()) throw CancellationException()
                slot.generation = admission() ?: return failed(permit.key, "foreground_unavailable").also { slot.prepared = it }
                gate.acquire(permit.key); slot.exclusive = true
                // Retain even an idle handle if process identity subsequently fails.
                slot.session = prepareSession()
                ChunkReply(permit.key, "prepared", "prepared", processesJson = processIdentity())
            } catch (_: CancellationException) { ChunkReply(permit.key, "cancelled", "cancelled_before_load") }
              catch (_: Throwable) { failed(permit.key, "chunk_prepare_failed") }
            slot.prepared = result
            return result
        }
    }

    fun load(key: String): ChunkReply {
        val slot = slot(key)
        synchronized(slot.monitor) {
            slot.loadResult?.let { return it }
            check(!slot.closeAttempted) { "chunk_gate_closed" }
            val result = try {
                check(slot.prepared?.status == "prepared" && admitted(slot))
                if (slot.cancelled.get()) throw CancellationException()
                slot.session!!.load(slot.permit!!, slot.cancelled)
                ChunkReply(key, "loaded", "loaded")
            } catch (_: CancellationException) { ChunkReply(key, "cancelled", "chunk_load_cancelled") }
              catch (_: Throwable) { failed(key, "chunk_load_failed") }
            slot.loadResult = result // Never automatically retry a failed load.
            return result
        }
    }

    fun next(key: String, window: ChunkWindow, path: String): ChunkReply {
        val slot = slot(key)
        synchronized(slot.monitor) {
            slot.calls[window]?.let { (oldPath, result) ->
                return if (oldPath == path) result else failed(key, "chunk_output_conflict")
            }
            check(!slot.closeAttempted) { "chunk_gate_closed" }
            val permit = slot.permit ?: return failed(key, "chunk_not_prepared")
            val count = permit.sampleRate.toLong() * 30
            if (window.start != slot.expected || window.index != window.start / count ||
                window.start % count != 0L || window.end != minOf(window.start + count, permit.totalFrames) ||
                window.start < 0 || window.end <= window.start) return failed(key, "chunk_window_invalid")
            var artifact: StageArtifact? = null
            val result = try {
                check(slot.loadResult?.status == "loaded" && admitted(slot))
                if (slot.cancelled.get()) throw CancellationException()
                // Observation of a permitted call entrance only: not raw,
                // cursor acceptance or a stop receipt. Logging cannot veto IO.
                runCatching { onNextStart(permit, window) }
                slot.session!!.next(window, slot.cancelled) { raw ->
                    artifact = publish(permit, window, path, raw)
                    if (raw.size > 16 * 1024 * 1024) throw StageOutputLimitExceeded()
                }
                check(artifact != null)
                slot.expected = window.end
                ChunkReply(key, "published", "chunk_persisted", artifact)
            } catch (error: Throwable) {
                if (error is StagePublicationFailure) artifact = error.candidate
                ChunkReply(key, if (error is CancellationException) "cancelled" else "failed",
                    when (error) {
                        is StageOutputLimitExceeded -> "raw_size_exceeded"
                        is StagePublicationFailure -> error.code
                        is CancellationException -> "chunk_call_cancelled"
                        else -> "chunk_call_failed"
                    }, artifact)
            }
            slot.calls[window] = path to result // Duplicate invocation cannot infer twice.
            return result
        }
    }

    /** This return boundary, rather than JSON or an exception classification,
     * is the local resource receipt consumed by the trusted Rust wrapper. */
    fun close(key: String) {
        val slot = slot(key)
        synchronized(slot.monitor) {
            if (slot.closed) return
            check(!slot.closeAttempted) { "chunk_cleanup_unknown" }
            slot.closeAttempted = true
            slot.session?.close() // Failure is sticky unknown; retain owner/exclusion.
            if (slot.exclusive) gate.release(key)
            slot.closed = true
            slot.monitor.notifyAll()
        }
    }
    fun awaitClosed(key: String) {
        val slot = slot(key)
        synchronized(slot.monitor) {
            while (!slot.closed) {
                check(!slot.closeAttempted) { "chunk_cleanup_unknown" }
                slot.monitor.wait() // Interruption propagates and is not a receipt.
            }
        }
    }
    fun release(key: String) {
        synchronized(slots) {
            val slot = slots[key] ?: error("chunk_gate_unknown")
            synchronized(slot.monitor) {
                check(slot.declared && slot.closed) { "chunk_not_closed" }
                slots.remove(key)
            }
        }
    }
    fun requireKnown(key: String) { slot(key) }
}
