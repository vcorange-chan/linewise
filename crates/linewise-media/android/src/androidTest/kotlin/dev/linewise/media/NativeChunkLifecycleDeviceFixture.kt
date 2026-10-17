package dev.linewise.media

import android.app.Instrumentation
import android.os.SystemClock
import dev.linewise.linewise_app.NativeMediaService
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** Actual service/Activity ownership fixture, with an idle session only. No
 * model is loaded and artificial fixture metadata is never a Rust permit. */
internal object NativeChunkLifecycleDeviceFixture {
    fun run(instrumentation: Instrumentation, pcm: File, directory: File): JSONObject {
        val context = instrumentation.targetContext
        val launch = checkNotNull(context.packageManager.getLaunchIntentForPackage(context.packageName))
        val first = instrumentation.startActivitySync(launch)
        val ready = CountDownLatch(1)
        var admitted = false
        instrumentation.runOnMainSync {
            NativeMediaService.startVisible(first) { value -> admitted = value; ready.countDown() }
        }
        check(ready.await(12, TimeUnit.SECONDS) && admitted) { "Foreground admission failed" }
        val generation = checkNotNull(NativeForegroundAdmission.current())
        val key = JSONObject().put("request_id", UUID.randomUUID().toString())
            .put("worker", JSONObject().put("owner_id", "lifecycle-fixture").put("term", 1))
            .put("generation", 1).put("stage_id", "a".repeat(64)).put("attempt", 1)
            .put("request_hash", "b".repeat(64)).put("broker_session", "controlled-no-model").toString()
        var declared = false
        var latest = first
        val monitor = instrumentation.addMonitor(first.javaClass.name, null, false)
        try {
            NativeStageRunner.beginChunkExecution(key); declared = true
            val fileHash = MessageDigest.getInstance("SHA-256").digest(pcm.readBytes())
                .joinToString("") { "%02x".format(it) }
            val file = JSONObject().put("path", pcm.path).put("sha256", fileHash).put("byte_len", pcm.length())
            val operation = JSONObject().put("kind", "transcribe").put("pcm", file).put("model", file).put("language", "en")
            val request = JSONObject().put("stage_id", "a".repeat(64)).put("request_hash", "b".repeat(64)).put("operation", operation)
            val record = JSONObject().put("key", JSONObject(key)).put("request", request)
                .put("output_path", File(directory, "idle-${UUID.randomUUID()}.json").path)
            val plan = JSONObject().put("version", 1).put("request_id", JSONObject(key).getString("request_id"))
                .put("sample_rate", 48000).put("channels", 1).put("total_frames", 48000)
                .put("chunk_frames", 1440000).put("context_policy", "independent")
                .put("source_pcm_hash", fileHash).put("model_hash", fileHash).put("language", "en")
            val wrapper = JSONObject().put("version", 1).put("stage_key_json", key).put("record", record)
                .put("plan_id", "c".repeat(64)).put("plan", plan).put("resume_start_frame", 0)
            val prepared = JSONObject(NativeStageRunner.prepareChunkSession(wrapper.toString()))
            check(prepared.getString("status") == "prepared") { "Idle session process binding unavailable" }
            check(NativePlatformOwner.gate.isBusy())
            instrumentation.runOnMainSync { first.recreate() }
            latest = checkNotNull(monitor.waitForActivityWithTimeout(20_000)) { "Recreated Activity not observed" }
            instrumentation.waitForIdleSync()
            check(latest !== first && NativeForegroundAdmission.current() == generation)
            check(NativePlatformOwner.gate.isBusy()) { "Activity recreation discarded idle owner" }
            NativeStageRunner.closeChunkSession(key)
            NativeStageRunner.awaitChunkClosed(key)
            NativeStageRunner.releaseChunkSession(key); declared = false
            check(!NativePlatformOwner.gate.isBusy())
            instrumentation.runOnMainSync { check(NativeMediaService.stopIfIdle(context)) }
            val deadline = SystemClock.elapsedRealtime() + 5000
            while (NativeForegroundAdmission.current() != null && SystemClock.elapsedRealtime() < deadline) Thread.sleep(20)
            check(NativeForegroundAdmission.current() == null) { "Service admission remained after stop" }
            return JSONObject().put("cases", 4).put("foreground_service", true)
                .put("activity_recreated", true).put("idle_session_retained", true)
                .put("close_confirmed", true).put("processes", prepared.getJSONObject("processes"))
                .put("models_run", 0).put("rust_jni_bridge", false).put("default_queue_route", false)
        } finally {
            instrumentation.removeMonitor(monitor)
            if (declared) runCatching { NativeStageRunner.closeChunkSession(key); NativeStageRunner.releaseChunkSession(key) }
            instrumentation.runOnMainSync { latest.finish(); NativeMediaService.stopIfIdle(context) }
        }
    }
}
