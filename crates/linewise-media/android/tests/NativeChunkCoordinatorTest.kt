package dev.linewise.media

import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.io.File
import java.io.FileOutputStream
import java.security.MessageDigest
import org.json.JSONObject

private fun await(latch: CountDownLatch) { check(latch.await(3, TimeUnit.SECONDS)) }
private class FakeSession : ChunkPlatformSession {
    val loads = AtomicInteger(); val calls = AtomicInteger(); val closes = AtomicInteger()
    var failLoad = false; var failClose = false
    var entered: CountDownLatch? = null; var proceed: CountDownLatch? = null
    var raw = "{\"language\":\"en\",\"segments\":[]}".toByteArray()
    override fun load(permit: ChunkPermit, cancelled: AtomicBoolean) {
        loads.incrementAndGet(); if (failLoad) error("injected")
    }
    override fun next(window: ChunkWindow, cancelled: AtomicBoolean, onRaw: (ByteArray) -> Unit) {
        calls.incrementAndGet(); entered?.countDown(); proceed?.let(::await)
        onRaw(raw) // Complete raw wins over cancellation arriving after native completion.
    }
    override fun close() { closes.incrementAndGet(); if (failClose) error("injected") }
}
private class Fixture {
    var generation: Long? = 1
    val session = FakeSession()
    val gate = NativeWorkGate()
    var preparations = 0; var publications = 0
    var publishFailure = false
    var observationFailure = false
    val published = mutableListOf<ByteArray>()
    val nextStarts = mutableListOf<Pair<String, ChunkWindow>>()
    val owner = NativeChunkCoordinator({ generation }, { "{}" }, {
        preparations++; session
    }, { _, _, path, raw ->
        publications++
        published += raw.copyOf()
        val artifact = StageArtifact(path, "a".repeat(64), raw.size.toLong())
        if (publishFailure) throw StagePublicationFailure(artifact)
        artifact
    }, gate, { permit, window ->
        nextStarts += permit.key to window
        if (observationFailure) error("injected observer failure")
    })
    fun permit(key: String = "key") = ChunkPermit(key, "immutable", "a".repeat(64),
        StageFile("pcm", "b".repeat(64), 100), StageFile("model", "c".repeat(64), 100),
        "en", 16000, 1, 600000, 0)
    fun prepared() { owner.begin("key"); check(owner.prepare(permit()).status == "prepared") }
    fun loaded() { prepared(); check(owner.load("key").status == "loaded") }
}

fun main() {
    var cases = 0
    fun test(body: () -> Unit) { body(); cases++ }
    val first = ChunkWindow(0, 0, 480000)
    test { // Begin-only/all-prefix recovery has a real no-resources receipt.
        val f = Fixture(); f.owner.begin("key"); f.owner.close("key"); f.owner.awaitClosed("key")
        f.owner.release("key"); check(f.preparations == 0 && !f.gate.isBusy())
    }
    test {
        val f = Fixture(); check(runCatching { f.owner.close("missing") }.isFailure)
        check(runCatching { f.owner.awaitClosed("missing") }.isFailure)
    }
    test {
        val f = Fixture(); f.generation = null; f.owner.begin("key")
        check(f.owner.prepare(f.permit()).code == "foreground_unavailable")
        f.owner.close("key"); check(f.preparations == 0)
    }
    test {
        val f = Fixture(); f.owner.cancel("key"); f.owner.begin("key")
        check(f.owner.prepare(f.permit()).status == "cancelled"); f.owner.close("key")
        check(f.preparations == 0)
    }
    test {
        val f = Fixture(); f.prepared()
        check(f.owner.prepare(f.permit()).status == "prepared" && f.preparations == 1)
        check(f.owner.prepare(f.permit().copy(fingerprint = "changed")).code == "chunk_permit_conflict")
        f.owner.close("key")
    }
    test {
        val f = Fixture(); f.session.failLoad = true; f.prepared()
        check(f.owner.load("key").status == "failed"); check(f.owner.load("key").status == "failed")
        check(f.session.loads.get() == 1 && f.gate.isBusy()); f.owner.close("key")
        check(!f.gate.isBusy() && f.session.closes.get() == 1)
    }
    test {
        val f = Fixture(); f.loaded()
        check(f.owner.next("key", first, "out").status == "published")
        check(f.owner.next("key", first, "out").status == "published")
        check(f.owner.next("key", first, "other").code == "chunk_output_conflict")
        check(f.session.calls.get() == 1 && f.publications == 1)
        check(f.nextStarts == listOf("key" to first)); f.owner.close("key")
    }
    test {
        val f = Fixture(); f.loaded()
        check(f.owner.next("key", ChunkWindow(1, 480000, 600000), "out").code == "chunk_window_invalid")
        check(f.session.calls.get() == 0 && f.nextStarts.isEmpty()); f.owner.close("key")
    }
    test {
        val f = Fixture(); f.loaded(); f.generation = 2
        check(f.owner.next("key", first, "out").status == "failed")
        check(f.session.calls.get() == 0 && f.nextStarts.isEmpty()); f.owner.close("key")
    }
    test {
        val f = Fixture(); f.loaded(); f.owner.cancelAll()
        check(f.owner.next("key", first, "out").status == "cancelled")
        check(f.session.calls.get() == 0 && f.nextStarts.isEmpty()); f.owner.close("key")
    }
    test { // A late cancel cannot destroy completed raw or race close past next.
        val f = Fixture(); f.loaded()
        val entered = CountDownLatch(1); val proceed = CountDownLatch(1)
        f.session.entered = entered; f.session.proceed = proceed
        var reply: ChunkReply? = null
        val worker = Thread { reply = f.owner.next("key", first, "out") }.apply { start() }
        await(entered); f.owner.cancel("key")
        val closed = AtomicBoolean(false)
        val closer = Thread { f.owner.close("key"); closed.set(true) }.apply { start() }
        Thread.sleep(25); check(!closed.get() && f.session.closes.get() == 0)
        proceed.countDown(); worker.join(3000); closer.join(3000)
        check(!worker.isAlive && !closer.isAlive && closed.get())
        check(reply?.status == "published" && f.publications == 1)
    }
    test {
        val f = Fixture(); f.loaded(); f.publishFailure = true
        val reply = f.owner.next("key", first, "out")
        check(reply.status == "failed" && reply.artifact?.path == "out")
        f.owner.close("key")
    }
    test {
        val f = Fixture(); f.loaded(); f.session.raw = ByteArray(16 * 1024 * 1024 + 1)
        val reply = f.owner.next("key", first, "out")
        check(reply.code == "raw_size_exceeded" && reply.artifact != null && f.publications == 1)
        f.owner.close("key")
    }
    test { // Cleanup error remains unknown and excludes another native owner.
        val f = Fixture(); f.prepared(); f.session.failClose = true
        check(runCatching { f.owner.close("key") }.isFailure && f.gate.isBusy())
        check(runCatching { f.owner.close("key") }.isFailure)
        check(runCatching { f.owner.release("key") }.isFailure)
        check(runCatching { f.gate.acquire("different") }.isFailure)
    }
    test {
        val f = Fixture(); f.owner.begin("key")
        val waiting = CountDownLatch(1); val interrupted = AtomicBoolean(false)
        val waiter = Thread { waiting.countDown(); try { f.owner.awaitClosed("key") }
            catch (_: InterruptedException) { interrupted.set(true) } }.apply { start() }
        await(waiting); waiter.interrupt(); waiter.join(3000)
        check(!waiter.isAlive && interrupted.get()); f.owner.close("key")
    }
    test {
        val f = Fixture(); f.prepared()
        check(runCatching { f.gate.acquire("legacy") }.isFailure)
        f.owner.close("key"); f.gate.acquire("legacy"); f.gate.release("legacy")
    }
    test {
        val f = Fixture(); f.loaded(); f.observationFailure = true
        check(f.owner.next("key", first, "a").status == "published")
        val second = ChunkWindow(1, 480000, 600000)
        check(f.owner.next("key", second, "b").status == "published")
        check(f.session.loads.get() == 1 && f.session.calls.get() == 2 && f.publications == 2)
        check(f.nextStarts == listOf("key" to first, "key" to second)); f.owner.close("key")
    }
    test {
        val f = Fixture(); f.prepared(); f.owner.close("key"); f.owner.close("key")
        check(f.session.closes.get() == 1); f.owner.release("key")
        check(runCatching { f.owner.load("key") }.isFailure)
    }
    test { // Actual coordinator callback + v2 encoder, controlled filesystem sink.
        val f = Fixture(); f.loaded()
        val raw = "{\"language\":\"en\",\"runtime\":{\"complete\":true},\"failed_projection\":{\"version\":1,\"code\":\"invalid_segment_evidence\",\"engine_segments\":[{\"index\":0,\"t0_10ms\":700,\"t1_10ms\":700,\"text_bytes_hex\":\"ffc300\"}]}}".toByteArray()
        f.session.raw = raw
        val reply = f.owner.next("key", first, "controlled-output")
        check(reply.status == "published" && f.published.single().contentEquals(raw))
        val envelope = NativeChunkEnvelope.encode("a".repeat(64), "{\"request_id\":\"controlled\"}",
            0, 0, 480000, f.published.single())
        val file = File.createTempFile("failed-projection-", ".json")
        try {
            FileOutputStream(file).use { it.write(envelope); it.fd.sync() }
            check(file.readBytes().contentEquals(envelope))
            val decoded = JSONObject(file.readText())
            check(decoded.getString("response_sha256") == MessageDigest.getInstance("SHA-256")
                .digest(raw).joinToString("") { "%02x".format(it) })
            check(!decoded.getJSONObject("response").has("segments"))
            check(decoded.getJSONObject("response").getJSONObject("failed_projection")
                .getJSONArray("engine_segments").getJSONObject(0).getString("text_bytes_hex") == "ffc300")
            check(envelope.toString(Charsets.UTF_8).endsWith(raw.toString(Charsets.UTF_8) + "}"))
            check(f.owner.next("key", first, "controlled-output").status == "published")
            check(f.session.calls.get() == 1 && f.publications == 1)
        } finally { check(file.delete()); f.owner.close("key") }
        check(f.session.closes.get() == 1 && !f.gate.isBusy())
    }
    test {
        val notifications = AtomicInteger()
        NativeForegroundAdmission.onRevoked { error("injected observer failure") }
        NativeForegroundAdmission.onRevoked { notifications.incrementAndGet() }
        val old = NativeForegroundAdmission.admit()
        check(NativeForegroundAdmission.current() == old)
        NativeForegroundAdmission.revoke(old)
        check(NativeForegroundAdmission.current() == null && notifications.get() == 1)
        val newer = NativeForegroundAdmission.admit()
        NativeForegroundAdmission.revoke(old)
        check(NativeForegroundAdmission.current() == newer)
        NativeForegroundAdmission.revoke(newer)
        check(notifications.get() == 2)
    }
    test { // Actual private wire + production stage reject without FGS, no JNI.
        val key = "{\"stage_id\":\"s\",\"request_hash\":\"h\",\"request_id\":\"r\"}"
        val file = JSONObject().put("path", "unused").put("sha256", "a".repeat(64)).put("byte_len", 1)
        val operation = JSONObject().put("kind", "transcribe").put("pcm", file).put("model", file).put("language", "en")
        val record = JSONObject().put("key", JSONObject(key)).put("output_path", "unused")
            .put("request", JSONObject().put("stage_id", "s").put("request_hash", "h").put("operation", operation))
        val plan = JSONObject().put("version", 1).put("request_id", "r").put("sample_rate", 16000)
            .put("channels", 1).put("total_frames", 100).put("chunk_frames", 480000)
            .put("source_pcm_hash", "a".repeat(64)).put("model_hash", "a".repeat(64))
            .put("language", "en").put("context_policy", "independent")
        val wrapper = JSONObject().put("version", 1).put("stage_key_json", key).put("record", record)
            .put("plan", plan).put("plan_id", "c".repeat(64)).put("resume_start_frame", 0).toString()
        NativeStageRunner.beginChunkExecution(key)
        check(JSONObject(NativeStageRunner.prepareChunkSession(wrapper)).getString("code") == "foreground_unavailable")
        check(JSONObject(NativeStageRunner.executeStage(wrapper)).getString("code") == "foreground_unavailable")
        NativeStageRunner.closeChunkSession(key); NativeStageRunner.awaitChunkClosed(key)
        NativeStageRunner.releaseChunkSession(key)
        val generation = NativeForegroundAdmission.admit()
        try {
            check(JSONObject(NativeStageRunner.executeStage(wrapper)).getString("code") == "permit_conflict")
        } finally { NativeForegroundAdmission.revoke(generation); NativeStageRunner.releaseStage(key) }
    }
    println("NATIVE_CHUNK_COORDINATION_OK cases=$cases no_models=true")
}
