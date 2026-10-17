package dev.linewise.media

import java.io.File
import java.security.MessageDigest
import java.util.UUID
import org.json.JSONObject

/** Explicit instrumentation fixture only; no Activity/queue registration/model. */
internal object NativeStageDeviceFixture {
    fun run(source: File, directory: File): JSONObject {
        val original = hash(source)
        val output = File(directory, "stage-${UUID.randomUUID()}.wav")
        val first = wrapper(source, output)
        val key = first.getString("stage_key_json")
        val decoded = JSONObject(NativeStageRunner.executeFixtureStage(first.toString()))
        check(decoded.getString("status") == "exited" && decoded.getString("outcome") == "artifact")
        val recorded = decoded.getJSONObject("artifact")
        check(recorded.getString("path") == output.path && recorded.getString("sha256") == hash(output))
        check(recorded.getLong("byte_len") == output.length())
        val duplicate = JSONObject(NativeStageRunner.executeFixtureStage(first.toString()))
        check(duplicate.getJSONObject("artifact").getString("sha256") == recorded.getString("sha256"))
        NativeStageRunner.releaseStage(key)

        val collision = wrapper(source, output)
        val refused = JSONObject(NativeStageRunner.executeFixtureStage(collision.toString()))
        check(refused.getString("status") == "exited" && refused.getString("outcome") == "failed")
        check(recorded.getString("sha256") == hash(output))
        NativeStageRunner.releaseStage(collision.getString("stage_key_json"))

        val absent = File(directory, "cancelled-${UUID.randomUUID()}.wav")
        val before = wrapper(source, absent)
        NativeStageRunner.cancelStage(before.getString("stage_key_json"))
        val cancelled = JSONObject(NativeStageRunner.executeFixtureStage(before.toString()))
        check(cancelled.getString("status") == "exited" && cancelled.getString("outcome") == "cancelled")
        check(!absent.exists())
        NativeStageRunner.releaseStage(before.getString("stage_key_json"))
        check(hash(source) == original)
        return JSONObject().put("cases", 4).put("source_unchanged", true)
            .put("artifact_sha256", hash(output)).put("artifact_byte_len", output.length())
            .put("artifact_name", output.name)
            .put("model_run", false).put("jni_rust_bridge", false)
    }

    private fun wrapper(source: File, output: File): JSONObject {
        val operation = JSONObject().put("kind", "decode").put("source", JSONObject()
            .put("path", source.path).put("sha256", hash(source)).put("byte_len", source.length()))
        // Fixture transport is not a Rust permit: no authority is claimed. The
        // production worker supplies its own validated serde record and hashes.
        val stageId = "a".repeat(64); val requestHash = "b".repeat(64)
        val key = JSONObject().put("request_id", UUID.randomUUID().toString())
            .put("worker", JSONObject().put("owner_id", "instrumentation").put("term", 1))
            .put("generation", 1).put("stage_id", stageId).put("attempt", 1)
            .put("request_hash", requestHash).put("broker_session", "controlled-fixture")
        val record = JSONObject().put("key", key).put("request", JSONObject()
            .put("stage_id", stageId).put("request_hash", requestHash).put("operation", operation))
            .put("output_path", output.path).put("state", "permitted").put("revision", 0)
            .put("cancel_requested", false).put("artifact", JSONObject.NULL).put("stop", JSONObject.NULL)
        return JSONObject().put("version", 1).put("stage_key_json", key.toString()).put("record", record)
    }

    private fun hash(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().buffered(65536).use { stream ->
            val bytes = ByteArray(65536)
            while (true) { val count = stream.read(bytes); if (count < 0) break; digest.update(bytes, 0, count) }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }
}
