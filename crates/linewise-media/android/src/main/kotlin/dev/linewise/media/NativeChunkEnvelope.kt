package dev.linewise.media

import java.io.ByteArrayOutputStream
import java.security.MessageDigest
import org.json.JSONObject

/** Private v2 transport. Preserve response UTF-8 JSON bytes exactly: no parse,
 * text repair, timestamp handling or JSONObject reserialization of response. */
internal object NativeChunkEnvelope {
    fun encode(planId: String, executionJson: String, index: Long,
               startFrame: Long, endFrame: Long, response: ByteArray): ByteArray {
        require(planId.matches(Regex("[0-9a-f]{64}")))
        require(index >= 0 && startFrame >= 0 && endFrame > startFrame)
        // Only structural checking of trusted Rust metadata; its original JSON
        // string is embedded unchanged and Rust validates the full execution key.
        JSONObject(executionJson)
        val hash = MessageDigest.getInstance("SHA-256").digest(response)
            .joinToString("") { "%02x".format(it) }
        val prefix = ("{\"version\":2,\"plan_id\":" + JSONObject.quote(planId) +
            ",\"execution\":" + executionJson + ",\"window\":{\"index\":" + index +
            ",\"start_frame\":" + startFrame + ",\"end_frame\":" + endFrame +
            "},\"complete\":true,\"response_sha256\":" + JSONObject.quote(hash) +
            ",\"response\":").toByteArray(Charsets.UTF_8)
        return ByteArrayOutputStream().use { output ->
            output.write(prefix); output.write(response); output.write('}'.code)
            output.toByteArray()
        }
    }
}
