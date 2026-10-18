package dev.linewise.linewise_app

import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import dalvik.system.BaseDexClassLoader
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import dev.linewise.media.NativeStageRunner
import dev.linewise.media.LocalCtc
import java.io.File
import java.io.InputStream
import java.security.MessageDigest
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.RejectedExecutionException
import java.util.zip.ZipEntry
import java.util.zip.ZipFile

/** Resolve exactly the app ClassLoader's library. APK stored-entry paths are
 * valid dlopen paths, not files to canonicalize or extract into a second cache. */
private fun ctcRuntime(context: Context): LocalCtc.RuntimeLibrary {
    val loader = LocalCtc::class.java.classLoader as? BaseDexClassLoader
        ?: error("ctc_classloader_unavailable")
    val path = checkNotNull(loader.findLibrary("onnxruntime")) { "ctc_runtime_unavailable" }
    fun digest(stream: InputStream): String = stream.use {
        val hash = MessageDigest.getInstance("SHA-256")
        val block = ByteArray(65536)
        var total = 0L
        while (true) {
            val count = it.read(block)
            if (count < 0) break
            total += count
            check(total <= 64L * 1024 * 1024) { "ctc_runtime_size_exceeded" }
            hash.update(block, 0, count)
        }
        check(total > 0)
        hash.digest().joinToString("") { byte -> "%02x".format(byte) }
    }
    val separator = path.indexOf("!/")
    val sha = if (separator >= 0) {
        val apk = File(path.substring(0, separator)).canonicalFile
        val installed = (listOf(context.applicationInfo.sourceDir) +
            (context.applicationInfo.splitSourceDirs?.toList() ?: emptyList())).map { File(it).canonicalFile }
        check(apk in installed) { "ctc_runtime_not_in_app" }
        val member = path.substring(separator + 2)
        check(member.matches(Regex("lib/(arm64-v8a|x86_64|armeabi-v7a)/libonnxruntime\\.so")))
        ZipFile(apk).use { zip ->
            check(zip.entries().asSequence().count { it.name == member } == 1)
            val entry = checkNotNull(zip.getEntry(member))
            check(entry.method == ZipEntry.STORED)
            digest(zip.getInputStream(entry))
        }
    } else {
        val file = File(path).canonicalFile
        check(file.name == "libonnxruntime.so" && file.parentFile == File(context.applicationInfo.nativeLibraryDir).canonicalFile)
        digest(file.inputStream())
    }
    check(sha in setOf(
        "999ecfdb5b5a13e4097487773b6d71ce8a075408a237daab072e8f5e817bd78e", // official ARM64
        "e3e67500ac56271802355bad3a46dcfcb90ce6392d9c4793b5a2c48da0d2a4e9", // official x64
    )) { "ctc_runtime_bundle_hash_mismatch" }
    // Loads only the pinned runtime shared library, no ORT Session or model.
    System.loadLibrary("onnxruntime")
    return LocalCtc.RuntimeLibrary(path, sha)
}

/** Engine-scoped transport. Never capture an Activity in a surviving handler. */
internal fun installNativeMediaChannel(
    engine: FlutterEngine,
    context: Context,
    visible: () -> Boolean,
) {
    val appContext = context.applicationContext
    LocalCtc.configureRuntime { ctcRuntime(appContext) }
    val main = Handler(Looper.getMainLooper())
    val inspections = ThreadPoolExecutor(1, 1, 0L, TimeUnit.MILLISECONDS,
        ArrayBlockingQueue<Runnable>(1), { runnable ->
            Thread(runnable, "linewise-ctc-model-inspection").apply { isDaemon = true }
        }, ThreadPoolExecutor.AbortPolicy())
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
                "validateAlignmentModel" -> {
                    val path = call.argument<String>("path")
                    if (path.isNullOrBlank()) result.success(false)
                    else try {
                        inspections.execute {
                            val valid = LocalCtc.inspectModel(path)
                            main.post { result.success(valid) }
                        }
                    } catch (_: RejectedExecutionException) { result.success(false) }
                }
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
