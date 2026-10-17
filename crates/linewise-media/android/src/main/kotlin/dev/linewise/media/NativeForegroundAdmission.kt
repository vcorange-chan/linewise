package dev.linewise.media

/** Actual service admission, not an Activity visibility guess. Revocation never
 * signs stop; it only seals new calls and notifies the current resource owner. */
object NativeForegroundAdmission {
    private var next = 0L
    private var active: Long? = null
    private val revoked = mutableListOf<() -> Unit>()
    @Synchronized fun current(): Long? = active
    @Synchronized fun admit(): Long {
        check(active == null) { "foreground_already_admitted" }
        next += 1; check(next > 0); active = next
        return next
    }
    fun revoke(generation: Long) {
        val callbacks = synchronized(this) {
            if (active != generation) return
            active = null
            revoked.toList()
        }
        callbacks.forEach { runCatching { it() } }
    }
    @Synchronized internal fun onRevoked(callback: () -> Unit) { revoked += callback }
}

internal object NativePlatformOwner { val gate = NativeWorkGate() }
