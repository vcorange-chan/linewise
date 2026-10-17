package dev.linewise.media

import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.os.SystemClock
import java.io.File
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean

/** Local IO adapter only. Grounded edits, mute planning and course rules remain Rust. */
object LocalMediaDecoder {
    data class DecodeReport(
        val sampleRateHz: Int,
        val channels: Int,
        val frames: Long,
        val durationMs: Long,
        val fileSha256: String,
    ) {
        fun asMap(): Map<String, Any> = mapOf(
            "sampleRateHz" to sampleRateHz, "channels" to channels,
            "frames" to frames, "durationMs" to durationMs, "fileSha256" to fileSha256,
        )
    }

    /** Call on a worker thread. File paths refer to local, already granted/copied files. */
    @JvmStatic
    fun decode(sourcePath: String, targetPath: String, cancelled: AtomicBoolean = AtomicBoolean(false)): DecodeReport {
        return decodeWithLifecycle(sourcePath, targetPath, cancelled, {}, {})
    }

    internal fun decodeWithLifecycle(
        sourcePath: String, targetPath: String, cancelled: AtomicBoolean,
        onDecoded: (DecodeReport) -> Unit, onExited: () -> Unit,
    ): DecodeReport {
        var extractor: MediaExtractor? = null
        var codec: MediaCodec? = null
        var started = false
        var target: File? = null
        var ownsTarget = false
        var completed = false
        try {
            val source = File(sourcePath).canonicalFile
            val outputTarget = File(targetPath).canonicalFile
            target = outputTarget
            require(source.isFile) { "Local media source is unavailable" }
            require(source != outputTarget) { "Source cannot be overwritten" }
            if (cancelled.get()) throw CancellationException("Media decoding cancelled")
            check(outputTarget.createNewFile()) { "Output already exists" }
            ownsTarget = true
            val mediaExtractor = MediaExtractor()
            extractor = mediaExtractor
            mediaExtractor.setDataSource(source.path)
            val track = (0 until mediaExtractor.trackCount).firstOrNull {
                mediaExtractor.getTrackFormat(it).getString(MediaFormat.KEY_MIME)?.startsWith("audio/") == true
            } ?: error("Source has no supported audio track")
            val format = mediaExtractor.getTrackFormat(track)
            // Timeline belongs to the container, including initial/trailing audio gaps.
            val durationUs = (0 until mediaExtractor.trackCount).map { mediaExtractor.getTrackFormat(it) }
                .filter { it.containsKey(MediaFormat.KEY_DURATION) }
                .maxOfOrNull { it.getLong(MediaFormat.KEY_DURATION) } ?: 0L
            require(durationUs in 1..14_400_000_000L) { "Media duration must be known and at most four hours" }
            val mime = format.getString(MediaFormat.KEY_MIME) ?: error("Audio format missing")
            mediaExtractor.selectTrack(track)
            var sampleRate = format.getInteger(MediaFormat.KEY_SAMPLE_RATE)
            var channels = format.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
            require(sampleRate > 0 && channels in 1..32) { "Invalid audio format" }
            var encoding = AudioFormat.ENCODING_PCM_16BIT
            val report = RandomAccessFile(outputTarget, "rw").use { output ->
                output.write(ByteArray(44))
                val writer = PcmWriter(output, sampleRate, channels, cancelled)
                if (mime == "audio/raw") {
                    if (format.containsKey(MediaFormat.KEY_PCM_ENCODING)) encoding = format.getInteger(MediaFormat.KEY_PCM_ENCODING)
                    val input = ByteBuffer.allocateDirect(65536)
                    while (true) {
                        checkCancelled(cancelled)
                        input.clear()
                        val size = mediaExtractor.readSampleData(input, 0)
                        if (size < 0) break
                        input.position(0); input.limit(size)
                        writer.write(input, encoding, mediaExtractor.sampleTime)
                        mediaExtractor.advance()
                    }
                } else {
                    format.setInteger(MediaFormat.KEY_PCM_ENCODING, AudioFormat.ENCODING_PCM_16BIT)
                    val decoder = MediaCodec.createDecoderByType(mime)
                    codec = decoder
                    decoder.configure(format, null, null, 0)
                    decoder.start(); started = true
                    var inputEnded = false
                    var outputEnded = false
                    val info = MediaCodec.BufferInfo()
                    var lastProgress = SystemClock.elapsedRealtime()
                    while (!outputEnded) {
                        checkCancelled(cancelled)
                        check(SystemClock.elapsedRealtime() - lastProgress < 30_000) { "Audio decoder stalled" }
                        if (!inputEnded) {
                            val index = decoder.dequeueInputBuffer(10_000)
                            if (index >= 0) {
                                val buffer = decoder.getInputBuffer(index) ?: error("Decoder input unavailable")
                                buffer.clear()
                                val size = mediaExtractor.readSampleData(buffer, 0)
                                if (size < 0) {
                                    decoder.queueInputBuffer(index, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                                    inputEnded = true
                                } else {
                                    decoder.queueInputBuffer(index, 0, size, mediaExtractor.sampleTime.coerceAtLeast(0), 0)
                                    mediaExtractor.advance()
                                }
                                lastProgress = SystemClock.elapsedRealtime()
                            }
                        }
                        when (val index = decoder.dequeueOutputBuffer(info, 10_000)) {
                            MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                                val actual = decoder.outputFormat
                                sampleRate = actual.getInteger(MediaFormat.KEY_SAMPLE_RATE)
                                channels = actual.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
                                encoding = if (actual.containsKey(MediaFormat.KEY_PCM_ENCODING)) actual.getInteger(MediaFormat.KEY_PCM_ENCODING) else AudioFormat.ENCODING_PCM_16BIT
                                writer.setFormat(sampleRate, channels)
                                lastProgress = SystemClock.elapsedRealtime()
                            }
                            MediaCodec.INFO_TRY_AGAIN_LATER, MediaCodec.INFO_OUTPUT_BUFFERS_CHANGED -> Unit
                            else -> if (index >= 0) {
                                try {
                                    if (info.size > 0 && info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0) {
                                        val buffer = decoder.getOutputBuffer(index) ?: error("Decoder output unavailable")
                                        buffer.position(info.offset); buffer.limit(info.offset + info.size)
                                        writer.write(buffer, encoding, info.presentationTimeUs)
                                    }
                                    outputEnded = info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0
                                    lastProgress = SystemClock.elapsedRealtime()
                                } finally { decoder.releaseOutputBuffer(index, false) }
                            }
                        }
                    }
                }
                require(writer.frames > 0) { "Decoded audio is empty" }
                writer.finish(durationUs)
                checkCancelled(cancelled)
                val digest = MessageDigest.getInstance("SHA-256")
                outputTarget.inputStream().buffered(65536).use { input ->
                    val block = ByteArray(65536)
                    while (true) {
                        checkCancelled(cancelled)
                        val count = input.read(block)
                        if (count < 0) break
                        digest.update(block, 0, count)
                    }
                }
                DecodeReport(sampleRate, channels, writer.frames, writer.frames * 1000 / sampleRate,
                    digest.digest().joinToString("") { "%02x".format(it) })
            }
            completed = true
            onDecoded(report)
            return report
        } catch (failure: Throwable) {
            if (ownsTarget && !completed) target?.delete()
            throw failure
        } finally {
            NativeResourceCleanup.finish(listOf(
                { if (started) codec?.stop() },
                { codec?.release() },
                { extractor?.release() },
            ), onExited)
        }
    }

    private fun checkCancelled(cancelled: AtomicBoolean) {
        if (cancelled.get() || Thread.currentThread().isInterrupted) throw CancellationException("Media decoding cancelled")
    }

    private class PcmWriter(private val output: RandomAccessFile, private var rate: Int, private var channels: Int, private val cancelled: AtomicBoolean) {
        var frames: Long = 0; private set
        private val scratch = ByteArray(65536)
        fun setFormat(newRate: Int, newChannels: Int) {
            require(newRate > 0 && newChannels in 1..32) { "Invalid decoded format" }
            check(frames == 0L || (newRate == rate && newChannels == channels)) { "Audio format changed mid-stream" }
            rate = newRate; channels = newChannels
        }
        fun write(buffer: ByteBuffer, encoding: Int, presentationUs: Long) {
            require(presentationUs in -1_000_000L..14_400_000_000L) { "Decoded timestamp exceeds timeline limit" }
            val width = when (encoding) {
                AudioFormat.ENCODING_PCM_16BIT -> 2
                AudioFormat.ENCODING_PCM_FLOAT -> 4
                else -> error("Unsupported decoded PCM encoding")
            }
            require(buffer.remaining() % (width * channels) == 0) { "Partial decoded PCM frame" }
            val clockFrame = (presentationUs.coerceAtLeast(0) * rate + 500_000) / 1_000_000
            val tolerance = maxOf(1, rate / 1000)
            if (clockFrame > frames + tolerance) writeZeros(clockFrame - frames)
            check(clockFrame >= frames - tolerance) { "Decoded audio timestamps overlap" }
            val count = buffer.remaining() / (width * channels)
            require((frames + count) * channels * 2 <= 0xffff_ffffL - 36) { "Decoded WAV exceeds RIFF capacity" }
            require(frames + count <= rate.toLong() * 14400) { "Decoded audio exceeds four hours" }
            buffer.order(ByteOrder.LITTLE_ENDIAN)
            if (width == 2) {
                while (buffer.hasRemaining()) {
                    val length = minOf(scratch.size, buffer.remaining())
                    buffer.get(scratch, 0, length); output.write(scratch, 0, length)
                }
            } else {
                var offset = 0
                while (buffer.hasRemaining()) {
                    val value = buffer.float
                    require(value.isFinite()) { "Invalid float PCM sample" }
                    val sample = (value.coerceIn(-1f, 1f) * 32767f).toInt()
                    scratch[offset++] = sample.toByte(); scratch[offset++] = (sample shr 8).toByte()
                    if (offset == scratch.size) { output.write(scratch); offset = 0 }
                }
                if (offset > 0) output.write(scratch, 0, offset)
            }
            frames += count
        }
        private fun writeZeros(count: Long) {
            require(count >= 0 && frames + count <= rate.toLong() * 14400) { "Audio gap exceeds timeline limit" }
            require((frames + count) * channels * 2 <= 0xffff_ffffL - 36) { "Decoded WAV exceeds RIFF capacity" }
            scratch.fill(0)
            var remaining = count * channels * 2
            while (remaining > 0) {
                checkCancelled(cancelled)
                val length = minOf(scratch.size.toLong(), remaining).toInt()
                output.write(scratch, 0, length); remaining -= length
            }
            frames += count
        }
        fun finish(durationUs: Long) {
            val timelineFrames = (durationUs * rate + 999_999) / 1_000_000
            if (frames < timelineFrames) writeZeros(timelineFrames - frames)
            else if (frames > timelineFrames) {
                // Remove decoder padding beyond the container duration, never speech
                // inside its timeline. AAC often decodes one partial padded frame.
                frames = timelineFrames
                output.setLength(44 + frames * channels * 2)
            }
            val size = frames * channels * 2
            val header = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN)
            header.put("RIFF".toByteArray(Charsets.US_ASCII)).putInt((size + 36).toInt())
            header.put("WAVEfmt ".toByteArray(Charsets.US_ASCII)).putInt(16).putShort(1)
            header.putShort(channels.toShort()).putInt(rate).putInt(rate * channels * 2)
            header.putShort((channels * 2).toShort()).putShort(16)
            header.put("data".toByteArray(Charsets.US_ASCII)).putInt(size.toInt())
            output.seek(0); output.write(header.array()); output.fd.sync()
        }
    }
}
