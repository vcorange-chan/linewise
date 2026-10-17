package dev.linewise.linewise_app

import android.os.Build
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import dev.linewise.media.NativeStageRunner

/** Thin UI transport. Long native ownership belongs to the app and Rust worker. */
class MainActivity : FlutterActivity() {
    private var visible = false
    override fun onResume() { super.onResume(); visible = true }
    override fun onPause() { visible = false; super.onPause() }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "dev.linewise/media")
            .setMethodCallHandler { call, result ->
                val done: (Map<String, Any>?, String?) -> Unit = { value, code ->
                    if (code == null) result.success(value)
                    else result.error(code, "Local media operation could not finish", null)
                }
                fun foreground(ready: () -> Unit) {
                    if (!visible) result.error("foreground_unavailable", "Open the app to start local processing", null)
                    else NativeMediaService.startVisible(this) { admitted ->
                        if (admitted) ready()
                        else result.error("foreground_unavailable", "Local processing service could not start", null)
                    }
                }
                when (call.method) {
                    "isEmulator" -> result.success(
                        Build.FINGERPRINT.startsWith("generic") || Build.HARDWARE.contains("goldfish") ||
                            Build.HARDWARE.contains("ranchu") || Build.MODEL.contains("sdk_gphone"))
                    "prepareNativeRuntime" -> foreground {
                        // Dart's dlopen does not associate JNI symbols with this
                        // Android ClassLoader. Admission must precede loading.
                        val registered = try {
                            System.loadLibrary("linewise_ffi")
                            NativeStageRunner.registerNative()
                        } catch (_: Throwable) { false }
                        if (registered) result.success(true)
                        else result.error("native_registration_failed", "Local processing bridge is unavailable", null)
                    }
                    "stopNativeRuntime" -> NativeMediaService.stopWhenIdle(this) { stopped ->
                        result.success(stopped)
                    }
                    "cancel" -> result.success(call.argument<String>("jobId")?.let(LegacyMediaOwner::cancel) ?: false)
                    "decode" -> {
                        val id = call.argument<String>("jobId")
                        val source = call.argument<String>("sourcePath")
                        val target = call.argument<String>("targetPath")
                        if (id.isNullOrBlank() || source.isNullOrBlank() || target.isNullOrBlank())
                            result.error("invalid_input", "Media paths and job ID are required", null)
                        else foreground { LegacyMediaOwner.decode(id, source, target, done) }
                    }
                    "transcribe" -> {
                        val id = call.argument<String>("jobId")
                        val model = call.argument<String>("modelPath")
                        val audio = call.argument<String>("audioPath")
                        val language = call.argument<String>("language")
                        val response = call.argument<String>("rawResponsePath")
                        if (id.isNullOrBlank() || model.isNullOrBlank() || audio.isNullOrBlank() ||
                            language.isNullOrBlank() || response.isNullOrBlank())
                            result.error("invalid_input", "Local speech inputs are required", null)
                        else foreground { LegacyMediaOwner.transcribe(id, model, audio, language, response, done) }
                    }
                    else -> result.notImplemented()
                }
            }
    }
    // Destruction/recreation removes only this UI. It cannot interrupt or detach
    // the synchronous native owner, and creates no second execution queue.
}
