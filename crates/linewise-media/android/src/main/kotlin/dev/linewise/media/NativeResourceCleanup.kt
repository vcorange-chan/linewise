package dev.linewise.media

/** Try every release action. A failure is not a stop receipt; suppressing one
 * release must never skip the remaining resources. No exception body is logged. */
internal object NativeResourceCleanup {
    fun finish(actions: List<() -> Unit>, confirmed: () -> Unit) {
        var failed = false
        for (action in actions) {
            try { action() } catch (_: Throwable) { failed = true }
        }
        if (failed) throw NativeCleanupUnconfirmed()
        confirmed()
    }
}
internal class NativeCleanupUnconfirmed : IllegalStateException("Native cleanup could not be confirmed")
