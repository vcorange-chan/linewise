package dev.linewise.linewise_app

private class StopFixture {
    var busy = false
    var requests = 0
    val timers = mutableListOf<() -> Unit>()
    val lifecycle = NativeServiceStopReceipts({ busy }, { delay, callback ->
        check(delay == 10_000L); timers += callback
    })
    val service = Any()
    fun alive() {
        check(lifecycle.reserveStart()); check(lifecycle.created(service))
        check(lifecycle.startCommand(service)); check(lifecycle.canAdmit())
    }
    fun request(): Boolean { requests++; return true }
}

fun main() {
    // No start was issued: repeated stop is idempotent without a system call.
    run {
        val f = StopFixture(); val replies = mutableListOf<Boolean>()
        repeat(2) { f.lifecycle.stop(f::request, replies::add) }
        check(replies == listOf(true, true) && f.requests == 0)
    }
    // Busy rejection neither requests stop nor seals the existing admission.
    run {
        val f = StopFixture(); f.alive(); f.busy = true
        val replies = mutableListOf<Boolean>()
        f.lifecycle.stop(f::request, replies::add)
        check(replies == listOf(false) && f.requests == 0 && f.lifecycle.canAdmit())
        check(f.lifecycle.reserveStart())
    }
    // stopService returning true does not acknowledge destruction.
    run {
        val f = StopFixture(); f.alive(); val replies = mutableListOf<Boolean>()
        f.lifecycle.stop(f::request, replies::add)
        check(f.requests == 1 && replies.isEmpty())
        check(!f.lifecycle.canAdmit() && !f.lifecycle.reserveStart())
        f.lifecycle.destroying(f.service); check(replies.isEmpty())
        f.lifecycle.destroyed(f.service); check(replies == listOf(true))
        f.timers.forEach { it() }; check(replies == listOf(true))
    }
    // A start already sent but not yet created is not a known absent service.
    run {
        val f = StopFixture(); check(f.lifecycle.reserveStart())
        val replies = mutableListOf<Boolean>(); f.lifecycle.stop(f::request, replies::add)
        check(replies.isEmpty() && !f.lifecycle.reserveStart())
        check(f.lifecycle.created(f.service)); check(!f.lifecycle.startCommand(f.service))
        f.lifecycle.destroyed(f.service); check(replies == listOf(true))
    }
    // A false system request result is still not an absence/exit proof.
    run {
        val f = StopFixture(); f.alive(); val replies = mutableListOf<Boolean>()
        f.lifecycle.stop({ false }, replies::add)
        check(replies.isEmpty()); f.timers.single()()
        check(replies == listOf(false) && !f.lifecycle.reserveStart())
        f.lifecycle.destroyed(f.service); check(replies == listOf(false))
        check(f.lifecycle.reserveStart())
    }
    // Timeout does not unseal admission; a later real destroy does.
    run {
        val f = StopFixture(); f.alive(); val replies = mutableListOf<Boolean>()
        f.lifecycle.stop(f::request, replies::add); f.timers.single()()
        check(replies == listOf(false) && !f.lifecycle.reserveStart())
        f.lifecycle.destroyed(f.service); check(replies == listOf(false))
        check(f.lifecycle.reserveStart())
    }
    // Multiple stop callers complete once each; one throwing callback cannot
    // prevent another receipt. Timers cannot deliver another callback later.
    run {
        val f = StopFixture(); f.alive(); var badCalls = 0
        f.lifecycle.stop(f::request) { check(it); badCalls++; error("controlled callback") }
        val replies = mutableListOf<Boolean>(); f.lifecycle.stop(f::request, replies::add)
        f.lifecycle.destroyed(f.service); f.timers.forEach { it() }
        check(badCalls == 1 && replies == listOf(true))
    }
    // An old instance's late lifecycle event cannot stop/ack the new instance.
    run {
        val f = StopFixture(); f.alive(); f.lifecycle.destroying(f.service)
        f.lifecycle.destroyed(f.service)
        val newer = Any(); check(f.lifecycle.reserveStart()); check(f.lifecycle.created(newer))
        check(f.lifecycle.startCommand(newer)); val replies = mutableListOf<Boolean>()
        f.lifecycle.stop(f::request, replies::add)
        f.lifecycle.destroying(f.service); f.lifecycle.destroyed(f.service)
        check(f.lifecycle.owner() === newer && replies.isEmpty())
        f.lifecycle.destroyed(newer); check(replies == listOf(true))
    }
    // A synchronously rejected start does not leave a fictitious live owner.
    run {
        val f = StopFixture(); check(f.lifecycle.reserveStart()); f.lifecycle.startFailed()
        val replies = mutableListOf<Boolean>(); f.lifecycle.stop(f::request, replies::add)
        check(replies == listOf(true) && f.requests == 0)
    }
    // Compatibility Boolean is just a stop request; it still blocks restarts.
    run {
        val f = StopFixture(); f.alive(); check(f.lifecycle.legacyStop(f::request))
        check(!f.lifecycle.reserveStart()); f.lifecycle.destroyed(f.service)
        check(f.lifecycle.reserveStart())
    }
    // A callback after actual destruction may reserve a new start. No later
    // old cleanup is allowed to revoke its owner or erase that start request.
    run {
        val f = StopFixture(); f.alive(); val newer = Any()
        f.lifecycle.stop(f::request) { check(it); check(f.lifecycle.reserveStart()); check(f.lifecycle.created(newer)) }
        f.lifecycle.destroying(f.service); check(!f.lifecycle.reserveStart())
        f.lifecycle.destroyed(f.service); check(f.lifecycle.startCommand(newer))
        check(f.lifecycle.canAdmit() && f.lifecycle.owner() === newer)
    }
    // A request exception is an unknown lifecycle outcome, never success.
    run {
        val f = StopFixture(); f.alive(); val replies = mutableListOf<Boolean>()
        f.lifecycle.stop({ error("controlled transport rejection") }, replies::add)
        check(replies == listOf(false) && !f.lifecycle.reserveStart())
        f.lifecycle.destroyed(f.service); f.timers.forEach { it() }
        check(replies == listOf(false) && f.lifecycle.reserveStart())
    }
    // A late first onStart after every caller timed out must not publish an
    // unsolicited foreground admission. It still needs actual destruction.
    run {
        val f = StopFixture(); check(f.lifecycle.reserveStart()); check(f.lifecycle.created(f.service))
        check(!f.lifecycle.startCommand(f.service, callerStillWaiting = false))
        f.lifecycle.destroying(f.service); check(!f.lifecycle.reserveStart())
        val replies = mutableListOf<Boolean>(); f.lifecycle.stop(f::request, replies::add)
        check(replies.isEmpty()); f.lifecycle.destroyed(f.service)
        check(replies == listOf(true))
    }
    println("NATIVE_SERVICE_STOP_RECEIPTS_OK cases=13")
}
