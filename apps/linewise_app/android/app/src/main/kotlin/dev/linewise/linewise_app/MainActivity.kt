package dev.linewise.linewise_app

import android.os.Build
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import dev.linewise.media.LocalMediaDecoder
import dev.linewise.media.LocalWhisper
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/** Native platform IO only; all course/edit/learning decisions stay in Rust. */
class MainActivity : FlutterActivity() {
    private val mediaWorker = Executors.newSingleThreadExecutor()
    private val mediaJobs = ConcurrentHashMap<String, AtomicBoolean>()

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "dev.linewise/media")
            .setMethodCallHandler { call, result ->
                when (call.method) {
                    "isEmulator" -> result.success(
                        Build.FINGERPRINT.startsWith("generic") ||
                            Build.HARDWARE.contains("goldfish") ||
                            Build.HARDWARE.contains("ranchu") ||
                            Build.MODEL.contains("sdk_gphone"),
                    )
                    "decode" -> {
                        val id = call.argument<String>("jobId")
                        val source = call.argument<String>("sourcePath")
                        val target = call.argument<String>("targetPath")
                        if (id.isNullOrBlank() || source.isNullOrBlank() || target.isNullOrBlank()) {
                            result.error("invalid_input", "Media paths and job ID are required", null)
                        } else {
                            val cancelled = AtomicBoolean(false)
                            if (mediaJobs.putIfAbsent(id, cancelled) != null) {
                                result.error("job_exists", "Media job is already running", null)
                            } else {
                                mediaWorker.execute {
                                    try {
                                        val report = LocalMediaDecoder.decode(source, target, cancelled)
                                        runOnUiThread { result.success(report.asMap()) }
                                    } catch (error: Exception) {
                                        runOnUiThread {
                                            result.error(
                                                if (cancelled.get()) "cancelled" else "decode_failed",
                                                "Local audio decoding could not finish", null,
                                            )
                                        }
                                    } finally {
                                        mediaJobs.remove(id)
                                    }
                                }
                            }
                        }
                    }
                    "cancel" -> {
                        val job = call.argument<String>("jobId")?.let(mediaJobs::get)
                        job?.set(true)
                        result.success(job != null)
                    }
                    "transcribe" -> {
                        val id = call.argument<String>("jobId")
                        val model = call.argument<String>("modelPath")
                        val audio = call.argument<String>("audioPath")
                        val language = call.argument<String>("language")
                        val responsePath = call.argument<String>("rawResponsePath")
                        if (id.isNullOrBlank() || model.isNullOrBlank() || audio.isNullOrBlank()
                            || language.isNullOrBlank() || responsePath.isNullOrBlank()) {
                            result.error("invalid_input", "Local speech inputs are required", null)
                        } else {
                            val cancelled = AtomicBoolean(false)
                            if (mediaJobs.putIfAbsent(id, cancelled) != null) {
                                result.error("job_exists", "Media job is already running", null)
                            } else {
                                mediaWorker.execute {
                                    try {
                                        val target = File(responsePath)
                                        require(!target.exists()) { "Speech output already exists" }
                                        val partial = File("$responsePath.part")
                                        val bytes = LocalWhisper.transcribeRaw(model, audio, language, cancelled)
                                        FileOutputStream(partial).use {
                                            it.write(bytes); it.flush(); it.fd.sync()
                                        }
                                        check(partial.renameTo(target)) { "Speech output could not be saved" }
                                        runOnUiThread { result.success(mapOf("rawPath" to target.path)) }
                                    } catch (error: Exception) {
                                        runOnUiThread { result.error(
                                            if (cancelled.get()) "cancelled" else "speech_failed",
                                            "Local speech recognition could not finish", null,
                                        ) }
                                    } finally { mediaJobs.remove(id) }
                                }
                            }
                        }
                    }
                    else -> result.notImplemented()
                }
            }
    }

    override fun onDestroy() {
        mediaJobs.values.forEach { it.set(true) }
        mediaWorker.shutdownNow()
        super.onDestroy()
    }
}
