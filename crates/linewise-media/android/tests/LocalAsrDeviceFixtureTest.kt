package dev.linewise.media

import java.nio.file.Files
import java.util.concurrent.CancellationException

internal object LocalAsrDeviceFixtureTest {
    fun verify() {
        val directory = Files.createTempDirectory("linewise-asr-fixture-").toFile()
        val raw = "{\"language\":\"en\",\"segments\":[{\"text\":\"Hello. This is a local audio test. We keep every word on the same timeline.\",\"words\":[]}],\"runtime\":{\"complete\":true}}".toByteArray()
        try {
            var calls = 0
            val report = LocalAsrDeviceFixture.run(directory, "a".repeat(64), { 123L }) { cancelled ->
                if (++calls == 1) raw else {
                    while (!cancelled.get()) Thread.sleep(1)
                    throw CancellationException()
                }
            }
            check(calls == 2 && !report.normalPassed && report.cancelPassed && report.cancelOutcome == "cancelled")
            check(directory.resolve("asr-response.json").readBytes().contentEquals(raw))
            calls = 0
            val late = LocalAsrDeviceFixture.run(directory, "a".repeat(64), { 123L }) { ++calls; raw }
            check(calls == 2 && !late.normalPassed && late.cancelPassed && late.cancelOutcome == "late_complete_preserved")
            check(directory.resolve("asr-late-cancel-response.json").readBytes().contentEquals(raw))
            println("LOCAL_ASR_DEVICE_AGGREGATION_OK cases=2 quality_failure_does_not_skip_cancel=true")
        } finally { directory.deleteRecursively() }
    }
}
