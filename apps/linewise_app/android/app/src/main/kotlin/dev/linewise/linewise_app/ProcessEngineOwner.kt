package dev.linewise.linewise_app

import java.lang.ref.WeakReference

/** Main-thread owner. Activity replacement must not lose Dart admission holds. */
internal class ProcessEngineOwner<E : Any>(
    private val create: (String, () -> Boolean) -> E,
) {
    private var engine: E? = null
    private var visibleHost: WeakReference<Any>? = null

    fun engine(initialRoute: String): E {
        engine?.let { return it }
        // Do not publish a partially initialized engine if startup throws.
        return create(initialRoute, ::hasVisibleHost).also { engine = it }
    }

    fun resumed(host: Any) { visibleHost = WeakReference(host) }

    fun detached(host: Any) {
        // A delayed callback from the old Activity cannot hide its replacement.
        if (visibleHost?.get() === host) visibleHost = null
    }

    fun hasVisibleHost(): Boolean = visibleHost?.get() != null
}
