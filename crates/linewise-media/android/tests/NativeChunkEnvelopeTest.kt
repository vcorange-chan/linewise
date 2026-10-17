package dev.linewise.media

import java.security.MessageDigest
import org.json.JSONObject

internal object NativeChunkEnvelopeTest {
    fun verify() {
        val execution = "{ \"request_id\" : \"opaque-原串\", \"generation\" : 7 }"
        val raw = "{ \"language\": \"en\", \"segments\": [ ], \"runtime\": {\"note\":\"👩‍💻\"} }\n".toByteArray(Charsets.UTF_8)
        val encoded = NativeChunkEnvelope.encode("a".repeat(64), execution, 3, 1440000, 1920000, raw)
        val value = JSONObject(encoded.toString(Charsets.UTF_8))
        check(value.getInt("version") == 2 && value.getBoolean("complete"))
        val hash = MessageDigest.getInstance("SHA-256").digest(raw).joinToString("") { "%02x".format(it) }
        check(value.getString("response_sha256") == hash)
        val marker = ",\"response\":".toByteArray()
        val position = (0..encoded.size - marker.size).last { index ->
            encoded.copyOfRange(index, index + marker.size).contentEquals(marker)
        } + marker.size
        check(encoded.copyOfRange(position, encoded.size - 1).contentEquals(raw))
        check(encoded.toString(Charsets.UTF_8).contains("\"execution\":" + execution + ",\"window\""))

        // Complete raw is evidence even if a later Rust parser rejects it. This
        // transport must neither parse the body nor repair invalid UTF-8 bytes.
        val invalid = byteArrayOf(0xc3.toByte(), 0x28)
        val retained = NativeChunkEnvelope.encode("b".repeat(64), execution, 0, 0, 1, invalid)
        check(retained.copyOfRange(retained.size - 3, retained.size - 1).contentEquals(invalid))
        check(runCatching { NativeChunkEnvelope.encode("x", execution, 0, 0, 1, raw) }.isFailure)
        check(runCatching { NativeChunkEnvelope.encode("a".repeat(64), execution, 0, 1, 1, raw) }.isFailure)
        // No JNI is present in this JVM: idle prepare/close must not load it.
        LocalWhisperSession.prepare().also { it.close(); it.close() }
        println("NATIVE_CHUNK_ENVELOPE_OK cases=4 exact_bytes=true no_body_parse=true")
    }
}
