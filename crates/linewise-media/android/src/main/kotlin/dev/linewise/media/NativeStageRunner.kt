package dev.linewise.media

import android.system.Os
import android.system.OsConstants
import java.io.File
import java.io.FileOutputStream
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean

/** Private synchronous Rust worker adapter. Not registered by the old Activity
 * route. Service admission/lifecycle wiring is a separate integration step. */
object NativeStageRunner {
    private val publisherLoaded by lazy { System.loadLibrary("linewise_whisper"); true }
    @JvmStatic private external fun publishNative(source: String, target: String): Int
    private val coordinator = NativeStageCoordinator(StageWork { permit, cancelled, emit, exited ->
        var enteredPlatform = false
        var ownsGate = false
        var exitConfirmed = false
        val confirmedExit = { exitConfirmed = true; exited() }
        try {
            permit.admissionGeneration?.let {
                if (NativeForegroundAdmission.current() != it) throw StageForegroundUnavailable()
            }
            NativePlatformOwner.gate.acquire(permit.keyJson); ownsGate = true
            val target = File(permit.outputPath)
            require(target.isAbsolute && target.parentFile?.isDirectory == true)
            // The durable Rust permit owns this exact path. This check avoids
            // wasted work; atomic rename, not this check, enforces no replacement.
            check(!target.exists())
            when (val operation = permit.operation) {
                is StageOperation.Decode -> {
                    verifyInput(operation.source, cancelled)
                    val partial = partial(target)
                    enteredPlatform = true
                    LocalMediaDecoder.decodeWithLifecycle(operation.source.path, partial.path, cancelled,
                        { emit(publish(partial, target)) }, confirmedExit)
                }
                is StageOperation.Transcribe -> {
                    verifyInput(operation.pcm, cancelled); verifyInput(operation.model, cancelled)
                    enteredPlatform = true
                    LocalWhisper.transcribeRawWithLifecycle(operation.model.path, operation.pcm.path,
                        operation.language, cancelled, { raw ->
                            emit(publishRaw(raw, target.path))
                            // Retain complete evidence before enforcing transport
                            // consumption limits; never truncate/discard raw.
                            if (raw.size > 16 * 1024 * 1024) throw StageOutputLimitExceeded()
                        }, confirmedExit)
                }
                is StageOperation.Align -> {
                    verifyInput(operation.pcm, cancelled); verifyInput(operation.model, cancelled)
                    operation.acoustic?.let { verifyInput(it.model, cancelled) }
                    enteredPlatform = true
                    LocalCtc.alignRawWithLifecycle(operation.model, operation.pcm,
                        operation.language, operation.sentences, cancelled, { raw ->
                            emit(publishRaw(raw, target.path))
                            if (raw.size > 16 * 1024 * 1024) throw StageOutputLimitExceeded()
                        }, confirmedExit, operation.acoustic?.json ?: "", target.path + ".ctc.json",
                        operation.evaluation, operation.originalRecordJson)
                }
            }
        } finally {
            // Explicit no-start receipt: no platform/native call was entered.
            if (!enteredPlatform) confirmedExit()
            if (ownsGate && exitConfirmed) NativePlatformOwner.gate.release(permit.keyJson)
        }
    }, { artifact -> identify(File(artifact.path)) == artifact }).also {
        NativeForegroundAdmission.onRevoked(it::cancelAll)
    }

    @JvmStatic external fun registerNative(): Boolean
    @JvmStatic fun executeStage(permitJson: String): String {
        val permit = NativeStageWire.permit(permitJson)
        // Retain even admission rejection as this permit's terminal result.
        // Later service admission cannot silently dispatch that same old permit.
        val generation = NativeForegroundAdmission.current() ?: 0L
        return NativeStageWire.outcome(coordinator.execute(permit.copy(admissionGeneration = generation)))
    }
    /** Controlled component fixture only. It proves platform IO without claiming
     * production FGS admission, Rust permits, or default queue integration. */
    internal fun executeFixtureStage(permitJson: String): String =
        NativeStageWire.outcome(coordinator.execute(NativeStageWire.permit(permitJson)))
    @JvmStatic fun cancelStage(stageKeyJson: String) { coordinator.cancel(stageKeyJson) }
    @JvmStatic fun releaseStage(stageKeyJson: String) { coordinator.release(stageKeyJson) }

    @JvmStatic fun beginChunkExecution(stageKeyJson: String) { NativeChunkBroker.begin(stageKeyJson) }
    @JvmStatic fun prepareChunkSession(wrapperJson: String): String = NativeChunkBroker.prepare(wrapperJson)
    @JvmStatic fun loadChunkSession(stageKeyJson: String): String = NativeChunkBroker.load(stageKeyJson)
    @JvmStatic fun nextChunkSession(wrapperJson: String): String = NativeChunkBroker.next(wrapperJson)
    @JvmStatic fun publishChunkManifest(wrapperJson: String): String = NativeChunkBroker.publishManifest(wrapperJson)
    @JvmStatic fun cancelChunkSession(stageKeyJson: String) { NativeChunkBroker.cancel(stageKeyJson) }
    @JvmStatic fun closeChunkSession(stageKeyJson: String) { NativeChunkBroker.close(stageKeyJson) }
    @JvmStatic fun awaitChunkClosed(stageKeyJson: String) { NativeChunkBroker.awaitClosed(stageKeyJson) }
    @JvmStatic fun releaseChunkSession(stageKeyJson: String) { NativeChunkBroker.release(stageKeyJson) }

    /** Common synchronous file IO for raw task/chunk evidence. The caller owns
     * authority and consumption policy; no parsing or implicit retry occurs. */
    internal fun publishRaw(raw: ByteArray, outputPath: String): StageArtifact {
        val target = File(outputPath)
        require(target.isAbsolute && target.parentFile?.isDirectory == true)
        val partial = partial(target)
        check(partial.createNewFile())
        FileOutputStream(partial).use { output -> output.write(raw); output.fd.sync() }
        return publish(partial, target)
    }

    private fun partial(target: File): File = File(target.parentFile, ".${target.name}.${UUID.randomUUID()}.part")

    private fun verifyInput(input: StageFile, cancelled: AtomicBoolean) {
        val actual = identify(File(input.path), cancelled)
        check(actual.sha256 == input.sha256 && actual.byteLen == input.byteLen)
    }

    private fun identify(file: File, cancelled: AtomicBoolean? = null): StageArtifact {
        check(file.isFile)
        val hash = MessageDigest.getInstance("SHA-256")
        var size = 0L
        file.inputStream().buffered(65536).use { stream ->
            val bytes = ByteArray(65536)
            while (true) {
                if (cancelled?.get() == true) throw CancellationException("Native input check cancelled")
                val count = stream.read(bytes)
                if (count < 0) break
                hash.update(bytes, 0, count); size += count
            }
        }
        return StageArtifact(file.path, hash.digest().joinToString("") { "%02x".format(it) }, size)
    }

    /** Keep a complete partial/final on any failure. The native no-replace
     * rename is atomic; unsupported kernels/filesystems fail closed. */
    private fun publish(partial: File, target: File): StageArtifact {
        val metadata = identify(partial).copy(path = target.path)
        var published = false
        try {
            check(publisherLoaded)
            when (publishNative(partial.path, target.path)) {
                0 -> published = true
                1 -> throw StagePublicationFailure(null, "atomic_publish_exists")
                2 -> throw StagePublicationFailure(null, "atomic_publish_unsupported")
                else -> throw StagePublicationFailure(null, "atomic_publish_failed")
            }
            val directory = Os.open(target.parentFile!!.path, OsConstants.O_RDONLY, 0)
            try { Os.fsync(directory) } finally { Os.close(directory) }
            return metadata
        } catch (failure: Throwable) {
            if (failure is StagePublicationFailure) throw failure
            // A renamed file survives cleanup errors. Do not pretend publication
            // durability succeeded merely because its bytes can be read back.
            throw StagePublicationFailure(if (published) metadata else null)
        }
    }
}
