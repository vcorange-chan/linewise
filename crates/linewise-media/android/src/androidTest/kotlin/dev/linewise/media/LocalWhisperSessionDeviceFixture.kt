package dev.linewise.media

import java.io.File
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean
import org.json.JSONArray
import org.json.JSONObject

/** Explicit synthetic low-level fixture: no durable Rust plan, cursor ACK,
 * foreground service, forced process death or default queue route is tested. */
internal object LocalWhisperSessionDeviceFixture {
    fun run(directory: File, model: String, audio: String, proofId: String): JSONObject {
        require(proofId.matches(Regex("[A-Za-z0-9_-]{1,80}")))
        val output = File(directory, "session-$proofId"); check(output.mkdir())
        val source = File(audio); val sourceHash = hash(source)
        val pcm = readFixture(source)
        val rate = 22050; val originalFrames = pcm.size / 2
        val totalFrames = originalFrames.toLong() * 5
        check(totalFrames > rate.toLong() * 30 && totalFrames < rate.toLong() * 60)
        val combined = File(output, "combined.wav"); check(combined.createNewFile())
        val length = pcm.size * 5
        val header = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN)
            .put("RIFF".toByteArray()).putInt(36 + length).put("WAVEfmt ".toByteArray())
            .putInt(16).putShort(1).putShort(1).putInt(rate).putInt(rate * 2)
            .putShort(2).putShort(16).put("data".toByteArray()).putInt(length).array()
        combined.outputStream().use { file -> file.write(header); repeat(5) { file.write(pcm) }; file.fd.sync() }
        val planId = "c".repeat(64) // Explicit test metadata, never a Rust plan hash/permit.
        val key = JSONObject().put("request_id", UUID.randomUUID().toString())
            .put("worker", JSONObject().put("owner_id", "instrumentation-session").put("term", 1))
            .put("generation", 1).put("stage_id", "a".repeat(64)).put("attempt", 1)
            .put("request_hash", "b".repeat(64)).put("broker_session", "controlled-session-fixture")
        val files = JSONArray()
        var loadCalls = 0; var nextCalls = 0; var closeCalls = 0
        val cancelled = AtomicBoolean(false)
        fun execute(start: Long, destination: File, execution: JSONObject) {
            val session = LocalWhisperSession.prepare()
            try {
                ++loadCalls
                session.load(model, combined.path, "en", rate, 1, totalFrames, start, cancelled)
                var frame = start
                while (frame < totalFrames) {
                    val end = minOf(frame + rate.toLong() * 30, totalFrames)
                    val index = frame / (rate.toLong() * 30)
                    val target = File(destination, "chunk-%06d.json".format(java.util.Locale.ROOT, index))
                    ++nextCalls
                    session.next(frame, end, cancelled) { raw ->
                        val artifact = NativeStageRunner.publishRaw(
                            NativeChunkEnvelope.encode(planId, execution.toString(), index, frame, end, raw), target.path)
                        // This fixture verifies file publication only. There is no
                        // SQLite cursor ACK or authority to resume a business task.
                        files.put(JSONObject().put("name", target.relativeTo(directory).invariantSeparatorsPath)
                            .put("sha256", artifact.sha256).put("byte_len", artifact.byteLen)
                            .put("window", JSONObject().put("index", index).put("start_frame", frame).put("end_frame", end))
                            .put("execution", execution))
                    }
                    frame = end // No next until this chunk's synchronous publication returned.
                }
            } finally { session.close(); ++closeCalls }
        }
        execute(0, output, key)
        val resumed = File(output, "resume"); check(resumed.mkdir())
        val resumedKey = JSONObject(key.toString()).put("attempt", 2).put("broker_session", "controlled-resumed-fixture")
        execute(rate.toLong() * 30, resumed, resumedKey)
        check(loadCalls == 2 && nextCalls == 3 && closeCalls == 2 && sourceHash == hash(source))
        return JSONObject().put("passed", true).put("scope", "direct_platform_session_not_rust_journal_or_fgs")
            .put("plan_id", planId).put("fixture_plan_is_trusted", false)
            .put("sample_rate", rate).put("channels", 1).put("total_frames", totalFrames)
            .put("combined_sha256", hash(combined)).put("source_unchanged", true)
            .put("source_sha256", sourceHash)
            .put("load_calls", loadCalls).put("next_calls", nextCalls).put("close_calls", closeCalls)
            .put("files", files)
    }

    private fun hash(file: File): String = MessageDigest.getInstance("SHA-256").let { digest ->
        file.inputStream().use { stream -> val bytes = ByteArray(65536)
            while (true) { val count = stream.read(bytes); if (count < 0) break; digest.update(bytes, 0, count) } }
        digest.digest().joinToString("") { "%02x".format(it) }
    }

    private fun readFixture(source: File): ByteArray = RandomAccessFile(source, "r").use { file ->
        fun integer(): Int = Integer.reverseBytes(file.readInt())
        fun short(): Int = java.lang.Short.reverseBytes(file.readShort()).toInt() and 65535
        check(file.readInt() == 0x52494646); val end = integer().toLong() + 8
        check(file.readInt() == 0x57415645)
        var pcm: ByteArray? = null; var format = false
        while (file.filePointer + 8 <= end) {
            val kind = file.readInt(); val size = integer(); check(size >= 0)
            val next = file.filePointer + size + size % 2; check(next <= end)
            if (kind == 0x666d7420) {
                check(size >= 16 && short() == 1 && short() == 1 && integer() == 22050)
                check(integer() == 44100 && short() == 2 && short() == 16); format = true
            } else if (kind == 0x64617461) {
                check(pcm == null && size in 2..1_000_000 && size % 2 == 0)
                pcm = ByteArray(size).also { file.readFully(it) }
            }
            file.seek(next)
        }
        check(format); pcm ?: error("Fixture PCM missing")
    }
}
