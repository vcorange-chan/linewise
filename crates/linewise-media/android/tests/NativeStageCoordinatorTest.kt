package dev.linewise.media

import java.io.File
import java.nio.file.Files
import java.security.MessageDigest
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import org.json.JSONObject

private fun await(latch: CountDownLatch) { check(latch.await(5, TimeUnit.SECONDS)) }
private fun artifact(file: File): StageArtifact = StageArtifact(file.path,
    MessageDigest.getInstance("SHA-256").digest(file.readBytes()).joinToString("") { "%02x".format(it) }, file.length())

fun main() {
    val directory = Files.createTempDirectory("linewise-native-stage-").toFile()
    try {
        val raw = "{\"text\":\"完整原件 👩‍💻\"}".toByteArray()
        val file = File(directory, "raw.json")
        val permit = StagePermit("{\"opaque\":1}", file.path, StageOperation.Decode(StageFile("source", "a".repeat(64), 1)))
        val calls = AtomicInteger()
        val before = NativeStageCoordinator(StageWork { _, _, _, _ -> calls.incrementAndGet() }, { true })
        before.cancel(permit.keyJson)
        check(before.execute(permit).let { it.status == "exited" && it.outcome == "cancelled" })
        check(calls.get() == 0)
        before.release(permit.keyJson); check(before.retainedCount() == 0)

        val entered = CountDownLatch(1); val release = CountDownLatch(1)
        val runner = NativeStageCoordinator(StageWork { _, cancelled, emit, exited ->
            calls.incrementAndGet(); entered.countDown(); await(release)
            check(cancelled.get())
            file.outputStream().use { it.write(raw); it.fd.sync() }
            emit(artifact(file)); exited()
        }, { artifact(file) == it })
        val first = AtomicReference<StageOutcome>(); val duplicate = AtomicReference<StageOutcome>()
        val one = Thread { first.set(runner.execute(permit)) }.apply { start() }
        await(entered)
        check(runCatching { runner.release(permit.keyJson) }.isFailure)
        val two = Thread { duplicate.set(runner.execute(permit)) }.apply { start() }
        runner.cancel(permit.keyJson); release.countDown()
        one.join(5000); two.join(5000); check(!one.isAlive && !two.isAlive)
        check(calls.get() == 1 && first.get() == duplicate.get())
        check(first.get().let { it.status == "exited" && it.outcome == "artifact" })
        check(file.readBytes().contentEquals(raw))
        check(runner.execute(permit.copy(outputPath = "different")).code == "permit_conflict")
        runner.release(permit.keyJson); check(runner.retainedCount() == 0)

        val uncertain = NativeStageCoordinator(StageWork { _, _, emit, _ ->
            emit(artifact(file)); throw NativeCleanupUnconfirmed()
        }, { artifact(file) == it }).execute(permit)
        check(uncertain.status == "unknown" && uncertain.artifact != null && file.readBytes().contentEquals(raw))

        val failed = NativeStageCoordinator(StageWork { _, _, _, exited ->
            try { error("body failed") } finally { exited() }
        }, { true }).execute(permit)
        check(failed.status == "exited" && failed.outcome == "failed")

        val invalid = NativeStageCoordinator(StageWork { _, _, emit, exited -> emit(artifact(file)); exited() }, { false }).execute(permit)
        check(invalid.status == "exited" && invalid.artifact == null && invalid.code == "artifact_verification_failed")
        check(file.readBytes().contentEquals(raw))

        val publication = NativeStageCoordinator(StageWork { _, _, _, exited ->
            try { throw StagePublicationFailure(artifact(file)) } finally { exited() }
        }, { artifact(file) == it }).execute(permit)
        check(publication.status == "exited" && publication.artifact != null && publication.outcome == "failed")
        check(publication.code == "artifact_publication_failed")

        val oversized = NativeStageCoordinator(StageWork { _, _, emit, exited ->
            try { emit(artifact(file)); throw StageOutputLimitExceeded() } finally { exited() }
        }, { artifact(file) == it }).execute(permit)
        check(oversized.status == "exited" && oversized.outcome == "failed" && oversized.artifact != null)
        check(oversized.code == "raw_size_exceeded" && file.readBytes().contentEquals(raw))

        val actions = mutableListOf<Int>(); var confirmed = false
        check(runCatching { NativeResourceCleanup.finish(listOf(
            { actions += 1; error("stop failed") }, { actions += 2 }, { actions += 3 },
        ), { confirmed = true }) }.exceptionOrNull() is NativeCleanupUnconfirmed)
        check(actions == listOf(1, 2, 3) && !confirmed)

        var rawBeforeCleanup = false; var completeExit = false
        LocalSpeechCall.runWithLifecycle(AtomicBoolean(false), { raw }, {}, {
            file.outputStream().use { output -> output.write(it); output.fd.sync() }
            rawBeforeCleanup = true; check(!completeExit)
        }, { check(rawBeforeCleanup); completeExit = true })
        check(completeExit && file.readBytes().contentEquals(raw))

        var noStart = false
        check(runCatching { LocalSpeechCall.runWithLifecycle(AtomicBoolean(true), { error("started") }, {}, {}, { noStart = true }) }.isFailure)
        check(noStart)

        val watcherEntered = CountDownLatch(1); val releaseWatcher = CountDownLatch(1)
        val saved = CountDownLatch(1); val lateCancel = AtomicBoolean(false)
        val exited = AtomicBoolean(false); val interruptRestored = AtomicBoolean(false)
        val joined = Thread {
            LocalSpeechCall.runWithLifecycle(lateCancel, {
                lateCancel.set(true); await(watcherEntered)
                Thread.currentThread().interrupt(); raw
            }, {
                watcherEntered.countDown()
                while (true) {
                    try { await(releaseWatcher); break } catch (_: InterruptedException) { }
                }
            }, { bytes ->
                file.outputStream().use { it.write(bytes); it.fd.sync() }; saved.countDown()
            }, { exited.set(true) })
            interruptRestored.set(Thread.currentThread().isInterrupted)
        }.apply { start() }
        await(saved)
        check(joined.isAlive && !exited.get() && file.readBytes().contentEquals(raw))
        releaseWatcher.countDown(); joined.join(5000)
        check(!joined.isAlive && exited.get() && interruptRestored.get())

        val key = "{\"request_id\":\"x\",\"stage_id\":\"s\",\"request_hash\":\"h\",\"worker\":{\"owner_id\":\"o\",\"term\":1},\"generation\":1,\"attempt\":1,\"broker_session\":\"b\"}"
        val wrapper = JSONObject().put("version", 1).put("stage_key_json", key).put("record", JSONObject()
            .put("key", JSONObject(key)).put("output_path", file.path).put("request", JSONObject()
                .put("stage_id", "s").put("request_hash", "h").put("operation", JSONObject()
                    .put("kind", "decode").put("source", JSONObject()
                        .put("path", "source").put("sha256", "a".repeat(64)).put("byte_len", 1)))))
        check(NativeStageWire.permit(wrapper.toString()).keyJson == key)
        val output = JSONObject(NativeStageWire.outcome(first.get()))
        check(output.getString("status") == "exited" && output.getJSONObject("artifact").getLong("byte_len") == raw.size.toLong())
        wrapper.getJSONObject("record").getJSONObject("key").put("attempt", 2)
        check(runCatching { NativeStageWire.permit(wrapper.toString()) }.isFailure)

        NativeChunkEnvelopeTest.verify()
        LocalAsrDeviceFixtureTest.verify()
        println("NATIVE_STAGE_COORDINATION_OK cases=14 precancel=true duplicate_once=true raw_preserved=true cleanup_unknown=true opaque_key=true")
    } finally { directory.deleteRecursively() }
}
