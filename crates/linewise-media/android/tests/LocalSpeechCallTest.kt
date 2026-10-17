package dev.linewise.media

import java.io.File
import java.nio.file.Files
import java.util.concurrent.CancellationException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

/** JVM coordination tests with an injected native boundary; no ASR quality claims. */
fun main() {
    var invoked = false
    try {
        LocalSpeechCall.run(AtomicBoolean(true), { invoked = true; byteArrayOf() }, {})
        error("already cancelled call started")
    } catch (_: CancellationException) { check(!invoked) }

    val cancelled = AtomicBoolean(false)
    val raw = "{\"segments\":[{\"text\":\"完整原件 👩‍💻\"}]}".toByteArray(Charsets.UTF_8)
    val returned = LocalSpeechCall.run(cancelled, { cancelled.set(true); raw }, {})
    check(returned === raw) { "late cancellation discarded/replaced the native response" }
    val archive = Files.createTempDirectory("linewise-raw-receipt-").toFile()
    try {
        val target = File(archive, "raw.json")
        target.outputStream().use { it.write(returned); it.fd.sync() }
        check(target.readBytes().contentEquals(raw))
    } finally { archive.deleteRecursively() }

    val entered = CountDownLatch(1)
    val cancelNotified = CountDownLatch(1)
    val release = CountDownLatch(1)
    val stopped = CountDownLatch(1)
    val request = AtomicBoolean(false)
    val outcome = AtomicReference<Throwable?>()
    val watcherThread = AtomicReference<Thread?>()
    val nativeThread = Thread {
        try {
            LocalSpeechCall.run(request, {
                entered.countDown()
                check(release.await(5, TimeUnit.SECONDS))
                throw CancellationException("native stopped without complete response")
            }, {
                watcherThread.set(Thread.currentThread())
                cancelNotified.countDown()
            })
            outcome.set(AssertionError("native cancellation became a successful response"))
        } catch (failure: Throwable) { outcome.set(failure) }
        finally { stopped.countDown() }
    }
    nativeThread.start()
    check(entered.await(5, TimeUnit.SECONDS))
    request.set(true)
    check(cancelNotified.await(5, TimeUnit.SECONDS))
    check(stopped.count == 1L) { "cancel notification was mistaken for native exit" }
    release.countDown()
    nativeThread.join(5_000)
    check(!nativeThread.isAlive)
    check(outcome.get() is CancellationException)
    check(watcherThread.get()?.isAlive == false) { "watcher survived the native call" }

    val exactFailure = IllegalStateException("native fixture failed")
    try {
        LocalSpeechCall.run(AtomicBoolean(false), { throw exactFailure }, {})
        error("native failure was swallowed")
    } catch (failure: IllegalStateException) { check(failure === exactFailure) }

    // join may be interrupted after a complete response. It must still drain the
    // watcher, preserve the raw bytes, and restore the caller's interrupt status.
    val interruptedResult = AtomicReference<ByteArray?>()
    val interruptRestored = AtomicBoolean(false)
    val lateCancel = AtomicBoolean(false)
    val watcherEntered = CountDownLatch(1)
    val nativeReturning = CountDownLatch(1)
    val releaseWatcher = CountDownLatch(1)
    val interrupted = Thread {
        interruptedResult.set(LocalSpeechCall.run(lateCancel, {
            lateCancel.set(true)
            check(watcherEntered.await(5, TimeUnit.SECONDS))
            Thread.currentThread().interrupt()
            nativeReturning.countDown()
            raw
        }, {
            watcherEntered.countDown()
            // Keep the watcher alive through its interrupt so the caller must
            // actually retry an interrupted join, rather than joining a thread
            // which happened to exit before the first join attempt.
            while (true) {
                try {
                    check(releaseWatcher.await(5, TimeUnit.SECONDS))
                    break
                } catch (_: InterruptedException) { /* release controlled by test */ }
            }
        }))
        interruptRestored.set(Thread.currentThread().isInterrupted)
    }
    interrupted.start()
    check(nativeReturning.await(5, TimeUnit.SECONDS))
    check(interrupted.isAlive && interruptedResult.get() == null)
    releaseWatcher.countDown()
    interrupted.join(5_000)
    check(!interrupted.isAlive)
    check(interruptedResult.get() === raw)
    check(interruptRestored.get())
    println("LOCAL_SPEECH_COORDINATION_OK cases=5 late_raw_preserved=true notification_is_not_exit=true watcher_joined=true")
}
