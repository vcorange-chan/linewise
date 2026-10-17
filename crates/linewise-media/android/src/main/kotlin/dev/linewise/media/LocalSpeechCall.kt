package dev.linewise.media

import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean

/** Owns a synchronous native call and joins its cancellation watcher before returning. */
internal object LocalSpeechCall {
    fun run(
        cancelled: AtomicBoolean,
        transcribe: () -> ByteArray,
        requestCancel: () -> Unit,
    ): ByteArray = runWithLifecycle(cancelled, transcribe, requestCancel, {}, {})

    /** onRaw runs before cleanup; onExited is a receipt only after watcher join. */
    fun runWithLifecycle(
        cancelled: AtomicBoolean,
        transcribe: () -> ByteArray,
        requestCancel: () -> Unit,
        onRaw: (ByteArray) -> Unit,
        onExited: () -> Unit,
    ): ByteArray = runValueWithLifecycle(cancelled, transcribe, requestCancel, onRaw, onExited)

    /** Shared call/watcher ownership for session open and each bounded next.
     * onExited is a call-local receipt, never an outer session stop proof. */
    fun <T> runValueWithLifecycle(
        cancelled: AtomicBoolean,
        body: () -> T,
        requestCancel: () -> Unit,
        onValue: (T) -> Unit,
        onExited: () -> Unit,
    ): T {
        if (cancelled.get()) { onExited(); throw CancellationException("Local ASR cancelled") }
        val running = AtomicBoolean(true)
        val watcher = Thread {
            try {
                while (running.get()) {
                    // Repeat while requested: native registration may follow the
                    // first notification. A notification is not a stop receipt.
                    if (cancelled.get()) requestCancel()
                    Thread.sleep(20)
                }
            } catch (_: InterruptedException) { /* native call returned */ }
        }.apply { isDaemon = true; name = "linewise-asr-cancellation"; start() }
        try {
            if (cancelled.get()) throw CancellationException("Local ASR cancelled")
            // A complete native response is evidence. Preserve these exact bytes
            // even if cancellation arrives as native returns; the caller must
            // persist them before deciding whether to start the next stage.
            return body().also(onValue)
        } finally {
            running.set(false)
            watcher.interrupt()
            var interrupted = false
            while (true) {
                try {
                    watcher.join()
                    break
                } catch (_: InterruptedException) {
                    // Thread interruption cannot discard a complete response or
                    // let its watcher outlive the call and cancel another task.
                    interrupted = true
                }
            }
            if (interrupted) Thread.currentThread().interrupt()
            onExited()
        }
    }
}
