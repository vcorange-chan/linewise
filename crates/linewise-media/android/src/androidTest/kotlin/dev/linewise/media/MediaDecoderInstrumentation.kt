package dev.linewise.media

import android.app.Activity
import android.app.Instrumentation
import android.os.Bundle
import java.io.File
import java.io.RandomAccessFile
import java.security.MessageDigest
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean
import android.os.SystemClock
import org.json.JSONObject
import java.util.zip.ZipFile
import android.os.Build
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Framework-only device test: no external test runner or network dependencies. */
class MediaDecoderInstrumentation : Instrumentation() {
    private var options = Bundle()
    override fun onCreate(arguments: Bundle?) { super.onCreate(arguments); options = arguments ?: Bundle(); start() }
    override fun onStart() {
        val result = Bundle()
        try {
            if (options.getString("ctcCompleteDirectory") == "true") {
                result.putString("stream", "LOCAL_CTC_COMPLETE_DIRECTORY ${checkNotNull(targetContext.getExternalFilesDir(null)).canonicalPath}\n")
                finish(Activity.RESULT_OK, result)
                return
            }
            options.getString("ctcCompletePermit")?.let { permit ->
                result.putString("stream", "LOCAL_CTC_COMPLETE_WORDS_COMPONENT_OK ${LocalCtcCompleteWordsDeviceFixture.run(targetContext, permit)}\n")
                finish(Activity.RESULT_OK, result)
                return
            }
            if (options.getString("processDomain") == "true") {
                // Actual target application domain; run-as reads alone cannot
                // establish untrusted_app SELinux access to boot identity.
                result.putString("stream", "NATIVE_PROCESS_DOMAIN_OK ${NativeChunkBroker.processes()}\n")
                finish(Activity.RESULT_OK, result)
                return
            }
            val directory = File(targetContext.filesDir, "media-proof").apply { mkdirs() }
            val source = File(directory, "local-video.mp4")
            context.assets.open("media-local-video.mp4").use { input -> source.outputStream().use { input.copyTo(it) } }
            val original = hash(source)
            val target = File(directory, "decoded.wav").apply { delete() }
            val report = LocalMediaDecoder.decode(source.path, target.path)
            check(report.sampleRateHz == 48000 && report.channels == 1) { "Decoded format differs" }
            check(report.durationMs in 950..1100 && report.frames > 0) { "Decoded timeline invalid" }
            check(report.fileSha256 == hash(target)) { "Decoded checksum differs" }
            check(original == hash(source)) { "Source video was modified" }
            check(target.length() == 44 + report.frames * 2) { "Decoded WAV length invalid" }
            check(runCatching { LocalMediaDecoder.decode(source.path, source.path) }.isFailure) { "Source overwrite accepted" }
            check(runCatching { LocalMediaDecoder.decode(source.path, target.path) }.isFailure) { "Artifact overwrite accepted" }
            val cancelled = File(directory, "cancelled.wav").apply { delete() }
            try {
                LocalMediaDecoder.decode(source.path, cancelled.path, AtomicBoolean(true))
                error("Cancellation was ignored")
            } catch (_: CancellationException) { check(!cancelled.exists()) }
            val offsetSource = File(directory, "offset-video.mp4")
            context.assets.open("media-offset-video.mp4").use { input -> offsetSource.outputStream().use { input.copyTo(it) } }
            val offsetTarget = File(directory, "offset-decoded.wav").apply { delete() }
            val offset = LocalMediaDecoder.decode(offsetSource.path, offsetTarget.path)
            check(offset.frames == 96000L && offset.durationMs == 2000L) { "Video audio offset changed container duration: $offset" }
            RandomAccessFile(offsetTarget, "r").use { file ->
                val silence = ByteArray(48000 * 2 * 400 / 1000)
                file.seek(44); file.readFully(silence)
                check(silence.all { it == 0.toByte() }) { "Initial audio offset was removed" }
                file.seek(44 + 48000 * 2 * 1600 / 1000); file.readFully(silence)
                check(silence.all { it == 0.toByte() }) { "Trailing video silence was removed" }
                file.seek(44 + 48000 * 2 * 700 / 1000); file.readFully(silence)
                check(silence.any { it != 0.toByte() }) { "Audio was replaced with silence" }
            }
            var asrProof = ""
            var speechPassed = true
            if (options.getString("stageRunner") == "true") {
                asrProof += "NATIVE_STAGE_FIXTURE_OK ${NativeStageDeviceFixture.run(source, directory)}\n"
            }
            if (options.getString("foregroundLifecycle") == "true") {
                asrProof += "NATIVE_CHUNK_LIFECYCLE_OK ${NativeChunkLifecycleDeviceFixture.run(this, target, directory)}\n"
            }
            var uiActivity: Activity? = null
            if (options.getString("withUi") == "true") {
                val launch = targetContext.packageManager.getLaunchIntentForPackage(targetContext.packageName)
                    ?: error("Main application activity missing")
                val activity = startActivitySync(launch)
                uiActivity = activity
                val engineGetter = FlutterActivity::class.java.getDeclaredMethod("getFlutterEngine").apply { isAccessible = true }
                val deadline = SystemClock.elapsedRealtime() + 60_000
                var displayed = false
                while (!displayed && SystemClock.elapsedRealtime() < deadline) {
                    runOnMainSync {
                        check(!activity.isFinishing && !activity.isDestroyed) { "Main application exited before ASR" }
                        val engine = engineGetter.invoke(activity) as? FlutterEngine
                        displayed = engine?.renderer?.isDisplayingFlutterUi == true
                    }
                    if (!displayed) Thread.sleep(50)
                }
                check(displayed) { "Full Flutter application did not display its first frame" }
                // Keep the actual Flutter engine, plugins and Rust library alive during ASR.
                Thread.sleep(3_000)
                check(isLibraryMapped("liblinewise_ffi.so")) {
                    "Shared Rust library is not loaded in the full application"
                }
                val debuggable = targetContext.applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0
                asrProof += "FULL_APP_FLUTTER_FIRST_FRAME_OK rustLibraryLoaded=true debuggable=$debuggable\n"
            }
            options.getString("model")?.let { model ->
                val audio = options.getString("audio") ?: error("ASR audio fixture path missing")
                asrProof += "LOCAL_ASR_BASELINE_OK rssKb=${processMemoryKb("VmRSS")} peakRssKb=${processMemoryKb("VmHWM")}\n"
                val jniHash = ZipFile(targetContext.applicationInfo.sourceDir).use { apk ->
                    val library = Build.SUPPORTED_ABIS.mapNotNull { apk.getEntry("lib/$it/liblinewise_whisper.so") }.firstOrNull()
                        ?: error("Installed JNI library missing")
                    val digest = MessageDigest.getInstance("SHA-256")
                    apk.getInputStream(library).use { input ->
                        val buffer = ByteArray(65536)
                        while (true) { val length = input.read(buffer); if (length < 0) break; digest.update(buffer, 0, length) }
                    }
                    digest.digest().joinToString("") { "%02x".format(it) }
                }
                val report = LocalAsrDeviceFixture.run(directory, jniHash, { processMemoryKb("VmHWM") }, options.getString("proofId") ?: "latest") { flag ->
                    LocalWhisper.transcribeRaw(model, audio, "en", flag)
                }
                asrProof += report.stream
                speechPassed = report.normalPassed && report.cancelPassed
                if (options.getString("sessionFixture") == "true") {
                    try {
                        val session = LocalWhisperSessionDeviceFixture.run(directory, model, audio,
                            options.getString("proofId") ?: error("Unique session proof ID required"))
                        asrProof += "LOCAL_WHISPER_SESSION_OK $session\n"
                    } catch (_: Throwable) {
                        speechPassed = false
                        asrProof += "LOCAL_WHISPER_SESSION_FAILED code=session_fixture_failed\n"
                    }
                    asrProof += "SESSION_PROCESS_MEMORY_OK peakRssKb=${processMemoryKb("VmHWM")}\n"
                }
            }
            uiActivity?.let { activity -> runOnMainSync { activity.finish() } }
            result.putString("stream", "MEDIA_DECODE_OK ${report.asMap()}\nartifact=${target.path}\n$asrProof")
            finish(if (speechPassed) Activity.RESULT_OK else Activity.RESULT_CANCELED, result)
        } catch (failure: Throwable) {
            result.putString("stream", "MEDIA_DECODE_FAILED ${failure.javaClass.simpleName}: ${failure.message}\n")
            finish(Activity.RESULT_CANCELED, result)
        }
    }
    private fun hash(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().buffered().use { input ->
            val buffer = ByteArray(65536)
            while (true) { val size = input.read(buffer); if (size < 0) break; digest.update(buffer, 0, size) }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }
    private fun processMemoryKb(field: String): Long = File("/proc/self/status").useLines { lines ->
        lines.first { it.startsWith("$field:") }.trim().split(Regex("\\s+"))[1].toLong()
    }
    /** Android may map an uncompressed library directly from base.apk, without its name in maps. */
    private fun isLibraryMapped(name: String): Boolean {
        val maps = File("/proc/self/maps").readLines()
        if (maps.any { it.contains(name) }) return true
        val apk = targetContext.applicationInfo.sourceDir
        return RandomAccessFile(apk, "r").use { file ->
            val tail = ByteArray(minOf(file.length(), 65557).toInt())
            file.seek(file.length() - tail.size); file.readFully(tail)
            val bytes = ByteBuffer.wrap(tail).order(ByteOrder.LITTLE_ENDIAN)
            val end = (tail.size - 22 downTo 0).firstOrNull { bytes.getInt(it) == 0x06054b50 }
                ?: error("APK ZIP directory missing")
            file.seek(bytes.getInt(end + 16).toLong() and 0xffffffffL)
            val entries = bytes.getShort(end + 10).toInt() and 0xffff
            repeat(entries) {
                val header = ByteArray(46); file.readFully(header)
                val entry = ByteBuffer.wrap(header).order(ByteOrder.LITTLE_ENDIAN)
                check(entry.getInt(0) == 0x02014b50) { "APK ZIP directory invalid" }
                val nameSize = entry.getShort(28).toInt() and 0xffff
                val extraSize = entry.getShort(30).toInt() and 0xffff
                val commentSize = entry.getShort(32).toInt() and 0xffff
                val entryName = ByteArray(nameSize); file.readFully(entryName)
                val libraryName = entryName.toString(Charsets.UTF_8)
                if (libraryName == "lib/${Build.SUPPORTED_ABIS.first()}/$name") {
                    check(entry.getShort(10).toInt() == 0) { "APK library is compressed and not separately mapped" }
                    val length = entry.getInt(24).toLong() and 0xffffffffL
                    file.seek((entry.getInt(42).toLong() and 0xffffffffL) + 26)
                    val local = ByteArray(4); file.readFully(local)
                    val localBytes = ByteBuffer.wrap(local).order(ByteOrder.LITTLE_ENDIAN)
                    val offset = file.filePointer + (localBytes.getShort(0).toInt() and 0xffff) + (localBytes.getShort(2).toInt() and 0xffff)
                    return@use maps.any { line ->
                        val fields = line.trim().split(Regex("\\s+"), limit = 6)
                        fields.size == 6 && fields[5] == apk && fields[1].contains('x') &&
                            fields[2].toLong(16) in offset until offset + length
                    }
                }
                file.seek(file.filePointer + extraSize + commentSize)
            }
            false
        }
    }
}
