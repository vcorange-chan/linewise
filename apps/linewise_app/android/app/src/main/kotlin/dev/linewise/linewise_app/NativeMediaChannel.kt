package dev.linewise.linewise_app

import android.content.Context
import android.os.Build
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import dev.linewise.media.NativeStageRunner

/** Engine-scoped transport. Never capture an Activity in a surviving handler. */
internal fun installNativeMediaChannel(
    engine: FlutterEngine,
    context: Context,
    visible: () -> Boolean,
) {
    val appContext = context.applicationContext
    MethodChannel(engine.dartExecutor.binaryMessenger, "dev.linewise/media")
        .setMethodCallHandler { call, result ->
            val done: (Map<String, Any>?, String?) -> Unit = { value, code ->
                if (code == null) result.success(value)
                else result.error(code, "Local media operation could not finish", null)
            }
            fun foreground(ready: () -> Unit) {
                if (!visible()) result.error("foreground_unavailable", "Open the app to start local processing", null)
                else NativeMediaService.startVisible(appContext) { admitted ->
                    if (admitted) ready()
                    else result.error("foreground_unavailable", "Local processing service could not start", null)
                }
            }
            when (call.method) {
                "isEmulator" -> result.success(
                    Build.FINGERPRINT.startsWith("generic") || Build.HARDWARE.contains("goldfish") ||
                        Build.HARDWARE.contains("ranchu") || Build.MODEL.contains("sdk_gphone"))
                "prepareNativeRuntime" -> foreground {
                    val registered = try {
                        System.loadLibrary("linewise_ffi")
                        NativeStageRunner.registerNative()
                    } catch (_: Throwable) { false }
                    if (registered) result.success(true)
                    else result.error("native_registration_failed", "Local processing bridge is unavailable", null)
                }
                "stopNativeRuntime" -> NativeMediaService.stopWhenIdle(appContext) { stopped ->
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
