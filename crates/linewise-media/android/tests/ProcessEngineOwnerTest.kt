package dev.linewise.linewise_app

private class EngineState {
    var pendingAdmission = false
    var cleanupOwned = false
}

fun main() {
    // Lazy creation neither starts an engine nor admits background work.
    run {
        var calls = 0
        val owner = ProcessEngineOwner { _: String, visible: () -> Boolean ->
            calls++; check(!visible()); EngineState()
        }
        check(calls == 0 && !owner.hasVisibleHost())
        owner.engine("/")
        check(calls == 1 && !owner.hasVisibleHost())
    }
    // Only the first initial route runs; a replacement reuses the live state.
    run {
        val routes = mutableListOf<String>()
        val owner = ProcessEngineOwner { route: String, _: () -> Boolean ->
            routes += route; EngineState()
        }
        val oldHost = Any(); owner.resumed(oldHost)
        val engine = owner.engine("/native-short")
        engine.pendingAdmission = true; engine.cleanupOwned = true
        owner.detached(oldHost)
        val replacement = owner.engine("/")
        check(replacement === engine && replacement.pendingAdmission && replacement.cleanupOwned)
        check(routes == listOf("/native-short"))
    }
    // Late callbacks from an old host cannot revoke the current visible host.
    run {
        val owner = ProcessEngineOwner { _: String, _: () -> Boolean -> EngineState() }
        val oldHost = Any(); val newHost = Any()
        owner.resumed(oldHost); owner.resumed(newHost)
        owner.detached(oldHost); check(owner.hasVisibleHost())
        owner.detached(newHost); check(!owner.hasVisibleHost())
        owner.detached(oldHost); check(!owner.hasVisibleHost())
    }
    // The engine's channel sees current visibility, not a captured Activity flag.
    run {
        lateinit var visible: () -> Boolean
        val owner = ProcessEngineOwner { _: String, current: () -> Boolean ->
            visible = current; EngineState()
        }
        owner.engine("/"); check(!visible())
        val host = Any(); owner.resumed(host); check(visible())
        owner.detached(host); check(!visible())
        val next = Any(); owner.resumed(next); check(visible())
    }
    // A failed creation never publishes a broken engine or consumes its route.
    run {
        var attempts = 0
        val owner = ProcessEngineOwner { _: String, _: () -> Boolean ->
            attempts++
            if (attempts == 1) error("controlled engine startup failure")
            EngineState()
        }
        check(runCatching { owner.engine("/failed") }.isFailure)
        val engine = owner.engine("/retry")
        check(owner.engine("/ignored") === engine && attempts == 2)
    }
    // Detaching UI does not replace the engine that holds final cleanup duty.
    run {
        val owner = ProcessEngineOwner { _: String, _: () -> Boolean -> EngineState() }
        val host = Any(); owner.resumed(host)
        val engine = owner.engine("/")
        engine.cleanupOwned = true; engine.pendingAdmission = true
        owner.detached(host)
        check(!owner.hasVisibleHost() && owner.engine("/") === engine)
        engine.pendingAdmission = false
        check(engine.cleanupOwned)
        engine.cleanupOwned = false
        check(!owner.engine("/").cleanupOwned)
    }
    println("PROCESS_ENGINE_OWNER_OK cases=6")
}
