package dev.linewise.media

import org.json.JSONArray
import org.json.JSONObject

/** Identity bytes come from Rust; JSON parsing here is only private transport. */
internal object NativeStageWire {
    fun permit(input: String): StagePermit {
        val wrapper = JSONObject(input)
        require(wrapper.getInt("version") == 1)
        val keyJson = wrapper.getString("stage_key_json")
        val record = wrapper.getJSONObject("record")
        require(same(JSONObject(keyJson), record.getJSONObject("key")))
        val request = record.getJSONObject("request")
        val key = JSONObject(keyJson)
        require(key.getString("stage_id") == request.getString("stage_id"))
        require(key.getString("request_hash") == request.getString("request_hash"))
        val operation = request.getJSONObject("operation")
        val evaluation = if (operation.has("evaluation") && !operation.isNull("evaluation")) {
            val value = operation.get("evaluation")
            when {
                value == "complete_words_v1" -> "complete_words_v1"
                value is JSONObject && value.length() == 1 && value.has("sentence_boundaries_v2") -> "sentence_boundaries_v2"
                else -> error("Unsupported native alignment evaluation")
            }
        } else null
        require(evaluation == null || operation.getString("kind") == "align")
        val parsed = when (operation.getString("kind")) {
            "decode" -> StageOperation.Decode(file(operation.getJSONObject("source")))
            "transcribe" -> StageOperation.Transcribe(
                file(operation.getJSONObject("pcm")), file(operation.getJSONObject("model")),
                operation.getString("language"),
            )
            "acoustic_only" -> StageOperation.Align(
                file(operation.getJSONObject("pcm")),
                file(operation.getJSONObject("acoustic").getJSONObject("model")),
                "und", listOf(operation.getString("subtitle_json")),
                operation.getJSONObject("acoustic").let { value ->
                    StageAcoustic(file(value.getJSONObject("model")), value.toString())
                }, "acoustic_only_v1", record.toString(),
            )
            "align" -> StageOperation.Align(
                file(operation.getJSONObject("pcm")), file(operation.getJSONObject("model")),
                operation.getString("language"), operation.getJSONArray("sentences").let { array ->
                    (0 until array.length()).map { array.getString(it) }
                },
                operation.optJSONObject("acoustic")?.let { value ->
                    StageAcoustic(file(value.getJSONObject("model")), value.toString())
                }, evaluation, if (evaluation != null) record.toString() else null,
            )
            else -> error("Unsupported native operation")
        }
        return StagePermit(keyJson, record.getString("output_path"), parsed)
    }

    fun outcome(value: StageOutcome): String = JSONObject().apply {
        put("key", JSONObject(value.keyJson))
        put("status", value.status); put("outcome", value.outcome); put("code", value.code)
        put("artifact", value.artifact?.let { file -> JSONObject().apply {
            put("path", file.path); put("sha256", file.sha256); put("byte_len", file.byteLen)
        } } ?: JSONObject.NULL)
    }.toString()

    private fun file(value: JSONObject): StageFile {
        val result = StageFile(value.getString("path"), value.getString("sha256"), value.getLong("byte_len"))
        require(result.byteLen > 0 && result.sha256.matches(Regex("[0-9a-f]{64}")))
        return result
    }

    private fun same(a: Any?, b: Any?): Boolean = when {
        a is JSONObject && b is JSONObject -> {
            val keys = a.keys().asSequence().toSet()
            keys == b.keys().asSequence().toSet() && keys.all { same(a.get(it), b.get(it)) }
        }
        a is JSONArray && b is JSONArray -> a.length() == b.length() && (0 until a.length()).all { same(a.get(it), b.get(it)) }
        else -> a == b
    }
}
