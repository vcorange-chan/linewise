package dev.linewise.media

import android.content.Context
import java.io.File
import java.security.MessageDigest
import org.json.JSONObject

/** Isolated real-ORT component probe. No Flutter/workspace, queue, ASR or API.
 * The Core-generated key is explicitly synthetic, not durable queue authority. */
internal object LocalCtcCompleteWordsDeviceFixture {
    fun run(context: Context, permitPath: String): JSONObject {
        val permitFile = File(permitPath).canonicalFile
        val directory = checkNotNull(permitFile.parentFile)
        val external = checkNotNull(context.getExternalFilesDir(null)).canonicalFile
        check(directory.parentFile == external && directory.name.matches(Regex("ctc-proof-[A-Za-z0-9_-]+")))
        check(permitFile.isFile && permitFile.length() in 1..16L * 1024 * 1024)
        val wrapper = permitFile.readText(Charsets.UTF_8)
        val permit = NativeStageWire.permit(wrapper)
        val operation = permit.operation as? StageOperation.Align ?: error("complete align required")
        check(operation.evaluation == "complete_words_v1")
        val key = JSONObject(permit.keyJson)
        check(key.getJSONObject("worker").getString("owner_id") == "synthetic-component-not-queue-authority")
        val model = File(operation.model.path).canonicalFile
        val pcm = File(operation.pcm.path).canonicalFile
        val output = File(permit.outputPath).canonicalFile
        check(model.path == operation.model.path && pcm.path == operation.pcm.path && output.path == permit.outputPath) {
            "Permit must use the actual Android canonical paths, not aliases"
        }
        check(model.parentFile == directory && pcm.parentFile == directory && output.parentFile == directory)
        check(!output.exists())
        val modelHash = hash(model); val pcmHash = hash(pcm)
        check(modelHash == operation.model.sha256 && pcmHash == operation.pcm.sha256)
        // Reuse the actual APK resolver and its pinned AAR verification without
        // creating a Flutter engine or opening the user's workspace/settings.
        val resolver = Class.forName("dev.linewise.linewise_app.NativeMediaChannelKt")
            .getDeclaredMethod("ctcRuntime", Context::class.java).apply { isAccessible = true }
        LocalCtc.configureRuntime { resolver.invoke(null, context) as LocalCtc.RuntimeLibrary }
        val outcome = try {
            JSONObject(NativeStageRunner.executeFixtureStage(wrapper))
        } finally {
            // execute is synchronous and the original coordinator owns exit.
            // Release retained transport state even if an assertion later fails.
            NativeStageRunner.releaseStage(permit.keyJson)
        }
        check(outcome.getString("status") == "exited" && outcome.getString("outcome") == "artifact")
        val artifact = outcome.getJSONObject("artifact")
        check(File(artifact.getString("path")).canonicalFile == output)
        check(artifact.getLong("byte_len") == output.length() && artifact.getString("sha256") == hash(output))
        val envelope = JSONObject(output.readText(Charsets.UTF_8))
        check(envelope.getString("format") == "linewise-native-alignment-evaluation-v1")
        check(envelope.getJSONObject("key").getString("request_hash") == key.getString("request_hash"))
        val report = envelope.getJSONObject("complete_evaluation")
        val binding = report.getJSONObject("binding")
        check(binding.getString("model_sha256") == modelHash && binding.getJSONObject("pcm").getString("sha256") == pcmHash)
        check(binding.getJSONArray("sentences").toString() == org.json.JSONArray(operation.sentences).toString())
        val words = report.getJSONArray("words"); check(words.length() > 0)
        check(envelope.getJSONObject("strict_response").getString("status") == "aligned")
        check(hash(model) == modelHash && hash(pcm) == pcmHash)
        return JSONObject().put("scope", "actual_complete_words_component_not_queue_acceptance")
            .put("report_word_count", words.length()).put("source_sentences", operation.sentences.size)
            .put("strict_status", envelope.getJSONObject("strict_response").getString("status"))
            .put("model_sha256", modelHash).put("pcm_sha256", pcmHash)
            .put("artifact_sha256", hash(output)).put("artifact_bytes", output.length())
            .put("artifact_path", output.path).put("actual_native_exit", true)
            .put("original_files_unchanged", true).put("formal_workspace_opened", false)
            .put("asr_or_api_run", false)
    }
    private fun hash(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().buffered(65536).use { input ->
            val buffer = ByteArray(65536)
            while (true) { val count = input.read(buffer); if (count < 0) break; digest.update(buffer,0,count) }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }
}
