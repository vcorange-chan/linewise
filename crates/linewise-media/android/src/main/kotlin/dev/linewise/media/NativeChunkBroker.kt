package dev.linewise.media

import android.os.Process
import android.util.Base64
import android.util.Log
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean

/** Private JNI transport only: no subtitle parse, journal ACK, retry or queue. */
internal object NativeChunkBroker {
    private val coordinator = NativeChunkCoordinator(
        NativeForegroundAdmission::current, ::processes,
        { object : ChunkPlatformSession {
            private val session = LocalWhisperSession.prepare()
            override fun load(permit: ChunkPermit, cancelled: AtomicBoolean) {
                verify(permit.pcm, cancelled); verify(permit.model, cancelled)
                session.load(permit.model.path, permit.pcm.path, permit.language, permit.sampleRate,
                    permit.channels, permit.totalFrames, permit.resume, cancelled)
            }
            override fun next(window: ChunkWindow, cancelled: AtomicBoolean, onRaw: (ByteArray) -> Unit) {
                session.next(window.start, window.end, cancelled, onRaw)
            }
            override fun close() { session.close() }
        } },
        { permit, window, path, raw -> NativeStageRunner.publishRaw(
            NativeChunkEnvelope.encode(permit.planId, permit.key, window.index,
                window.start, window.end, raw), path) }, NativePlatformOwner.gate,
        { permit, window ->
            // Original app-generated stage key and integer frames only. This
            // next-call entrance is not persisted raw/ACK or native exit proof.
            Log.i("LinewiseNativeChunk", JSONObject().apply {
                put("event", "next_start")
                put("key", JSONObject(permit.key))
                put("index", window.index); put("start_frame", window.start); put("end_frame", window.end)
            }.toString())
        },
    ).also { owner -> NativeForegroundAdmission.onRevoked(owner::cancelAll) }

    fun begin(key: String) { JSONObject(key); coordinator.begin(key) }
    fun cancel(key: String) { JSONObject(key); coordinator.cancel(key) }
    fun close(key: String) { coordinator.close(key) }
    fun awaitClosed(key: String) { coordinator.awaitClosed(key) }
    fun release(key: String) { coordinator.release(key) }
    fun prepare(input: String): String {
        val wrapper = JSONObject(input)
        require(wrapper.getInt("version") == 1)
        val stage = NativeStageWire.permit(input)
        val operation = stage.operation as? StageOperation.Transcribe ?: error("chunk_operation_invalid")
        val plan = wrapper.getJSONObject("plan")
        val rate = plan.getInt("sample_rate")
        val frames = plan.getLong("total_frames")
        val resume = wrapper.getLong("resume_start_frame")
        require(plan.getInt("version") == 1 && rate in 8000..384000 && frames > 0 &&
            plan.getInt("channels") in 1..32 && plan.getLong("chunk_frames") == rate.toLong() * 30 &&
            plan.getString("context_policy") == "independent" &&
            plan.getString("source_pcm_hash") == operation.pcm.sha256 &&
            plan.getString("model_hash") == operation.model.sha256 &&
            plan.getString("language") == operation.language &&
            plan.getString("request_id") == JSONObject(stage.keyJson).getString("request_id") &&
            resume in 0 until frames && resume % (rate.toLong() * 30) == 0L)
        val planId = wrapper.getString("plan_id")
        require(planId.matches(Regex("[0-9a-f]{64}")))
        return wire(coordinator.prepare(ChunkPermit(stage.keyJson, input, planId, operation.pcm,
            operation.model, operation.language, rate, plan.getInt("channels"), frames, resume)))
    }
    fun load(key: String): String = wire(coordinator.load(key))
    fun next(input: String): String {
        val wrapper = JSONObject(input)
        require(wrapper.getInt("version") == 1)
        val window = wrapper.getJSONObject("window")
        return wire(coordinator.next(wrapper.getString("stage_key_json"),
            ChunkWindow(window.getLong("index"), window.getLong("start_frame"), window.getLong("end_frame")),
            wrapper.getString("final_path")))
    }
    fun publishManifest(input: String): String {
        val wrapper = JSONObject(input)
        val stage = NativeStageWire.permit(input)
        coordinator.requireKnown(stage.keyJson)
        // Existing wire validates that record.key equals the opaque original.
        return try {
            val bytes = Base64.decode(wrapper.getString("body_base64"), Base64.NO_WRAP)
            wire(ChunkReply(stage.keyJson, "published", "manifest_persisted",
                NativeStageRunner.publishRaw(bytes, stage.outputPath)))
        } catch (failure: Throwable) {
            wire(ChunkReply(stage.keyJson, "failed", if (failure is StagePublicationFailure) failure.code
                else "manifest_publication_failed", (failure as? StagePublicationFailure)?.candidate))
        }
    }
    private fun wire(reply: ChunkReply): String = JSONObject().apply {
        put("version", 1); put("key", JSONObject(reply.key)); put("status", reply.status); put("code", reply.code)
        reply.processesJson?.let { put("processes", JSONObject(it)) }
        reply.artifact?.let { value -> put("artifact", JSONObject().apply {
            put("path", value.path); put("sha256", value.sha256); put("byte_len", value.byteLen)
        }) }
    }.toString()

    internal fun processes(): String {
        val boot = File("/proc/sys/kernel/random/boot_id").readText().trim()
        require(boot.matches(Regex("[0-9a-fA-F-]{36}")))
        val stat = File("/proc/self/stat").readText()
        val end = stat.lastIndexOf(')'); require(end > 0)
        val start = stat.substring(end + 1).trim().split(Regex("\\s+"))[19]
        require(start.toLong() > 0)
        val identity = JSONObject().apply {
            put("platform", "android"); put("boot_identity", boot)
            put("pid", Process.myPid()); put("start_token", start)
        }
        return JSONObject().put("coordinator", identity).put("runner", identity).toString()
    }
    private fun verify(input: StageFile, cancelled: AtomicBoolean) {
        val file = File(input.path)
        require(file.isAbsolute && file.length() == input.byteLen)
        val hash = MessageDigest.getInstance("SHA-256")
        file.inputStream().buffered(65536).use { source ->
            val buffer = ByteArray(65536)
            while (true) {
                if (cancelled.get()) throw CancellationException()
                val count = source.read(buffer); if (count < 0) break
                hash.update(buffer, 0, count)
            }
        }
        check(hash.digest().joinToString("") { "%02x".format(it) } == input.sha256)
    }
}
