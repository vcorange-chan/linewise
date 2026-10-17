# Shared synchronous native stage driver

The driver owns dispatch, persistence, cancellation forwarding, and settlement of
one already-claimed processing job. It does not select the next business stage,
parse transcripts, or authorize external request replay. `NativeStagePort` is
trusted platform IO, not a public JSON completion endpoint.

`run` verifies the original job worker/generation, exact accepted file digests,
and fresh canonical output directory before persisting a permit. Cancellation
before synchronous delivery reclaims only a still-Permitted record with the
distinct never-delivered proof. After `mark_running` succeeds, there is no
fallible preflight or asynchronous closure before `execute` on the same stack.
The owning processing worker must retain its OS lock for this entire call.

The cancel forwarder persists job cancellation before stage cancellation and
notifies the exact original key, including the before-execute tombstone window.
Cancellation immediately remains observable through the independent queue port;
it never means the native call has exited. The forwarder joins before broker
release. The single-call gate prevents a second call inside the same driver.

Complete published raw is verified and saved with the SQLite stage artifact
before semantic parsing. A missing reply artifact is recovered only from the
exact reserved final path, never a partial. If native exit is unknown,
`wait_for_exit` must keep the same synchronous owner alive until an independently
trusted exit proof arrives; a timeout or cancel return cannot resolve it. The
driver collects final output again after this wait, covering late publication.

Raw/stop transaction errors repeat only the same local idempotent write, holding
the original proof and worker ownership. No JNI call or paid operation is
repeated. Broker tombstones are released only after required persistence and the
actual stop receipt commit. Permanent local storage failure may keep settlement
pending; it cannot be represented as a completed cancellation.

An oversized or invalid artifact is refused as course input. Its exact owned
final file stays in place. An atomic no-replace `rejected.json` records version,
original complete key, typed reason, claimed metadata, and actual owned-file
metadata before the original real exit proof settles the stage. Large bodies
remain on disk; this does not claim their raw bytes entered SQLite or became a
valid transcript. A cleanup failure cannot replace successfully published
rejection evidence. Windows syncs the file before hard-link publication; Unix
also syncs the containing directory. This is not a cross-filesystem transaction
or a claim of tested hardware power-loss behavior.

Historical rejection is read only after SQLite confirms the original stage is
Stopped. The sidecar supplies no stop authority. Wrong version/key, malformed or
conflicting receipts cannot restart native execution or overwrite older facts.
Known rejected stages can release the active native slot and fail the original
job for review. After normal explicit handling, such as cancelling that failed
job, later FIFO work may continue; failed heads are not silently skipped.
Stopped valid artifacts are verified
and reused without another native call. An unconfirmed pre-crash stage still
needs separate process-death reconciliation; this module does not invent one.

Controlled tests use the actual SQLite tables/triggers, a real OS file lock
moved into the execution thread, and injected synchronous native IO. They cover
late cancellation/raw, unknown exit/late publication, lost artifact ACK, raw and
stop transaction failures, pre-admission and post-permit cancellation, changed
inputs, refused large/invalid/foreign artifacts, sidecar versus stop authority,
and corrupt historical receipts. They do not prove Android models, foreground
service lifetime, FFI wiring, a complete APK, or crash recovery across owners.
