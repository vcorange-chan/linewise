package dev.linewise.media;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.database.Cursor;
import android.database.sqlite.SQLiteDatabase;
import android.os.Bundle;
import android.os.Process;
import org.json.JSONArray;
import org.json.JSONObject;
import java.io.File;
import java.io.FileInputStream;
import java.io.RandomAccessFile;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.Locale;

/** Test-only standard Instrumentation. No product classes, native IO, writes or dispatch. */
public final class ProjectionReceiptInstrumentation extends Instrumentation {
    private static final String PACKAGE = "dev.linewise.linewise_app";
    private static final String OLD = "01a14b24-9429-7b36-9938-7d51d077fd41";
    private static final String CERT = "90672631504565476d74bae8f51b0a2d791a8aedefa7b71c80c8e0653dfe212c";
    private static final String RECIPE = "9c98c2af3ee7041f4c12903e7f79b7380edfd3d572dbc4608985f3286810ea27";
    private static final String MODEL = "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898";
    private static final String PAYLOAD = "040efdd1579cea1bc72034e84e775b6dfed88c5823f276ac993f908f14d5ed01";
    private Bundle arguments;

    @Override public void onCreate(Bundle args) { super.onCreate(args); arguments = args; start(); }
    @Override public void onStart() {
        JSONObject report = new JSONObject(); Bundle result = new Bundle(); int status = Activity.RESULT_CANCELED;
        try {
            String apk = arguments.getString("target_apk_sha256");
            String oldState = arguments.getString("expected_old_state");
            String next = arguments.getString("new_request_id");
            validateArguments(apk, oldState, next);
            ApplicationInfo app = getTargetContext().getApplicationInfo();
            require(PACKAGE.equals(getTargetContext().getPackageName()) && Process.myUid() == app.uid);
            require((app.flags & ApplicationInfo.FLAG_DEBUGGABLE) == 0);
            require(app.className == null || "android.app.Application".equals(app.className));
            require(apk.equals(fileHash(new File(app.sourceDir))));
            PackageInfo info = getTargetContext().getPackageManager().getPackageInfo(PACKAGE, PackageManager.GET_SIGNING_CERTIFICATES);
            Signature[] signatures = info.signingInfo.getApkContentsSigners();
            require(signatures.length == 1 && CERT.equals(hash(signatures[0].toByteArray())));
            report.put("target_apk_sha256", apk).put("target_debuggable", false).put("target_uid", app.uid)
                .put("instrumentation_pid", Process.myPid()).put("target_signature_verified", true);
            File root = getTargetContext().getFilesDir().getCanonicalFile();
            File database = new File(root, "workspace/linewise.sqlite");
            JSONObject before = databaseHashes(database);
            try (SQLiteDatabase db = SQLiteDatabase.openDatabase(database.getPath(), null,
                SQLiteDatabase.OPEN_READONLY | SQLiteDatabase.NO_LOCALIZED_COLLATORS)) {
                require(db.isReadOnly());
                report.put("old_task", readTask(db, root, OLD, oldState, true));
                if (next != null) report.put("new_task", readTask(db, root, next, "needs_manual", false));
            }
            JSONObject after = databaseHashes(database);
            report.put("db_files_before", before).put("db_files_after", after)
                .put("db_and_WAL_content_unchanged", same(before, after, "db") && same(before, after, "wal"))
                .put("shm_unchanged", same(before, after, "shm"));
            require(same(before, after, "db") && same(before, after, "wal"));
            require(apk.equals(fileHash(new File(app.sourceDir))));
            status = Activity.RESULT_OK; report.put("read_only_diagnostic_passed", true);
        } catch (Throwable error) {
            try { report.put("read_only_diagnostic_passed", false).put("error_type", error.getClass().getName()); }
            catch (Exception ignored) { }
        }
        result.putString("stream", "PROJECTION_RECEIPT_READ_ONLY " + report + "\n"); finish(status, result);
    }

    private static void validateArguments(String apk, String oldState, String next) {
        require(apk != null && apk.matches("[0-9a-f]{64}"));
        require("needs_manual".equals(oldState) || "cancelled".equals(oldState));
        require(next == null || ("cancelled".equals(oldState) && !OLD.equals(next)
            && next.matches("[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}")));
    }

    private static JSONObject readTask(SQLiteDatabase db, File root, String request, String expected, boolean old) throws Exception {
        JSONObject report = new JSONObject().put("request_id", request);
        try (Cursor row = db.rawQuery("SELECT state,stage,revision,generation,failure FROM processing_jobs WHERE request_id=?", new String[]{request})) {
            require(row.moveToFirst() && expected.equals(row.getString(0)) && "asr".equals(row.getString(1)));
            JSONObject job = new JSONObject().put("state", row.getString(0)).put("stage", row.getString(1))
                .put("revision", row.getLong(2)).put("generation", row.getLong(3));
            if (!row.isNull(4)) {
                byte[] bytes = row.getBlob(4); JSONObject failure = new JSONObject(new String(bytes, StandardCharsets.UTF_8));
                String code = failure.getString("code"); require(code.matches("[A-Za-z0-9_.:-]{1,256}"));
                job.put("failure_kind", failure.getString("kind")).put("failure_code", code).put("failure_blob_sha256", hash(bytes));
            }
            require(row.getLong(3) == 1); report.put("job", job); require(!row.moveToNext());
        }
        String planId; JSONObject planInput;
        try (Cursor row = db.rawQuery("SELECT plan_id,next_index,next_frame,revision,manifest,chain_hash,plan,plan_hash FROM asr_plans WHERE request_id=?", new String[]{request})) {
            require(row.moveToFirst() && hash(row.getBlob(6)).equals(row.getString(7)));
            planId = row.getString(0); JSONObject input = new JSONObject(new String(row.getBlob(6), StandardCharsets.UTF_8));
            planInput = input;
            require(row.getLong(1) == (old ? 94 : 0) && row.getLong(2) == (old ? 45120000L : 0) && row.isNull(4));
            if (!old) require(RECIPE.equals(input.getString("engine_recipe_hash")) && input.getLong("total_frames") == 480000
                && input.getLong("sample_rate") == 16000 && input.getLong("channels") == 1
                && MODEL.equals(input.getString("model_hash"))
                && "en".equals(input.getString("language")) && "independent".equals(input.getString("context_policy")));
            report.put("plan", new JSONObject().put("plan_id", planId).put("next_index", row.getLong(1))
                .put("next_frame", row.getLong(2)).put("revision", row.getLong(3)).put("manifest_present", false)
                .put("chain_hash", row.getString(5)).put("engine_recipe_hash", input.getString("engine_recipe_hash")));
            require(!row.moveToNext());
        }
        File parent = null; JSONArray stages = new JSONArray();
        try (Cursor rows = db.rawQuery("SELECT stage_id,attempt,state,record,record_hash,output_path FROM native_stages WHERE request_id=? ORDER BY attempt,stage_id", new String[]{request})) {
            while (rows.moveToNext()) {
                byte[] bytes = rows.getBlob(3); require(hash(bytes).equals(rows.getString(4)));
                JSONObject record = new JSONObject(new String(bytes, StandardCharsets.UTF_8));
                require("stopped".equals(rows.getString(2)) && !record.isNull("stop"));
                stages.put(new JSONObject().put("stage_id", rows.getString(0)).put("attempt", rows.getLong(1))
                    .put("state", rows.getString(2)).put("record_hash", rows.getString(4)).put("stop_present", true));
                JSONObject operation = record.getJSONObject("request").getJSONObject("operation");
                if ("transcribe".equals(operation.getString("kind"))) {
                    File output = new File(rows.getString(5)).getCanonicalFile();
                    require(output.getPath().startsWith(root.getPath() + File.separator) && parent == null); parent = output.getParentFile();
                    if (!old) report.put("input_binding", inputBinding(root, operation, planInput));
                }
            }
        }
        require(parent != null); report.put("native_stages", stages);
        JSONArray chunks = new JSONArray(); JSONObject published = new JSONObject();
        try (Cursor rows = db.rawQuery("SELECT chunk_index,accepted,raw,raw_hash,receipt,receipt_hash FROM asr_chunks WHERE plan_id=? ORDER BY chunk_index", new String[]{planId})) {
            while (rows.moveToNext()) {
                long index = rows.getLong(0); byte[] raw = rows.getBlob(2);
                require(index == chunks.length() && hash(raw).equals(rows.getString(3)) && hash(rows.getBlob(4)).equals(rows.getString(5)));
                require(rows.getInt(1) == (old ? 1 : 0));
                File file = new File(parent, String.format(Locale.ROOT, "chunk-%06d.json", index));
                require(file.isFile() && fileHash(file).equals(rows.getString(3)));
                published.put(file.getName(), rows.getString(3));
                JSONObject chunk = new JSONObject().put("index", index).put("accepted", old).put("raw_bytes", raw.length)
                    .put("raw_sha256", rows.getString(3)).put("receipt_sha256", rows.getString(5));
                if (!old) chunk.put("failed_projection_statistics", failedProjection(raw, request, planId));
                chunks.put(chunk);
            }
        }
        require(chunks.length() == (old ? 94 : 1));
        for (java.util.Iterator<String> names = published.keys(); names.hasNext();) {
            String name = names.next(); require(published.getString(name).equals(fileHash(new File(parent, name))));
        }
        require(!new File(parent, old ? "chunk-000094.json" : "chunk-000001.json").exists());
        return report.put("chunks", chunks).put("raw_count", chunks.length()).put("accepted_count", old ? 94 : 0)
            .put("published_raw", published).put("published_raw_content_unchanged", true);
    }

    private static JSONObject inputBinding(File root, JSONObject operation, JSONObject plan) throws Exception {
        File pcm = new File(operation.getJSONObject("pcm").getString("path")).getCanonicalFile();
        File model = new File(operation.getJSONObject("model").getString("path")).getCanonicalFile();
        String prefix = root.getCanonicalPath() + File.separator;
        require(pcm.getPath().startsWith(prefix) && model.getPath().startsWith(prefix));
        String pcmBefore = fileHash(pcm), modelBefore = fileHash(model);
        require(MODEL.equals(plan.getString("model_hash")) && MODEL.equals(modelBefore)
            && modelBefore.equals(operation.getJSONObject("model").getString("sha256"))
            && pcmBefore.equals(plan.getString("source_pcm_hash"))
            && pcmBefore.equals(operation.getJSONObject("pcm").getString("sha256")));
        JSONObject binding = pcmWindow(pcm).put("model_file_sha256", modelBefore).put("pcm_file_sha256", pcmBefore);
        require(fileHash(pcm).equals(pcmBefore) && fileHash(model).equals(modelBefore));
        return binding.put("model_and_pcm_content_unchanged", true);
    }

    private static JSONObject pcmWindow(File pcm) throws Exception {
        try (RandomAccessFile input = new RandomAccessFile(pcm, "r")) {
            byte[] header = new byte[12]; input.readFully(header);
            require(new String(header, 0, 4, StandardCharsets.US_ASCII).equals("RIFF")
                && new String(header, 8, 4, StandardCharsets.US_ASCII).equals("WAVE"));
            long containerEnd = unsigned32(header, 4) + 8, dataOffset = -1, dataSize = 0;
            int channels = 0, rate = 0, bits = 0; boolean formatSeen = false;
            require(containerEnd >= 12 && containerEnd <= input.length());
            while (input.getFilePointer() + 8 <= containerEnd) {
                byte[] chunk = new byte[8]; input.readFully(chunk);
                long size = unsigned32(chunk, 4), offset = input.getFilePointer();
                require(size <= containerEnd - offset && size % 2 <= containerEnd - offset - size);
                String kind = new String(chunk, 0, 4, StandardCharsets.US_ASCII);
                if (kind.equals("fmt ")) {
                    require(!formatSeen && size >= 16); formatSeen = true;
                    byte[] format = new byte[16]; input.readFully(format);
                    ByteBuffer f = ByteBuffer.wrap(format).order(ByteOrder.LITTLE_ENDIAN);
                    require(Short.toUnsignedInt(f.getShort()) == 1);
                    channels = Short.toUnsignedInt(f.getShort()); rate = f.getInt();
                    bits = Short.toUnsignedInt(f.getShort(14));
                    require(f.getInt(8) == 32000 && Short.toUnsignedInt(f.getShort(12)) == 2);
                } else if (kind.equals("data")) {
                    require(dataOffset < 0); dataOffset = offset; dataSize = size;
                }
                input.seek(offset + size + size % 2);
            }
            require(input.getFilePointer() == containerEnd && formatSeen && channels == 1
                && rate == 16000 && bits == 16 && dataOffset >= 0 && dataSize == 480000L * 2);
            input.seek(dataOffset); MessageDigest digest = MessageDigest.getInstance("SHA-256"); byte[] buffer = new byte[65536];
            for (long remaining = dataSize; remaining > 0;) {
                int n = input.read(buffer, 0, (int) Math.min(remaining, buffer.length)); require(n > 0);
                digest.update(buffer, 0, n); remaining -= n;
            }
            String payload = hex(digest.digest()); require(PAYLOAD.equals(payload));
            return new JSONObject().put("sample_rate", rate).put("channels", channels).put("bits", bits)
                .put("start_frame", 0).put("end_frame", 480000).put("total_frames", dataSize / 2)
                .put("payload_bytes", dataSize).put("payload_sha256", payload);
        }
    }
    private static long unsigned32(byte[] bytes, int offset) {
        return Integer.toUnsignedLong(ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).getInt(offset));
    }

    private static JSONObject failedProjection(byte[] bytes, String request, String plan) throws Exception {
        String wire = new String(bytes, StandardCharsets.UTF_8); require(Arrays.equals(bytes, wire.getBytes(StandardCharsets.UTF_8)));
        JSONObject envelope = new JSONObject(wire); String marker = ",\"response\":";
        int start = wire.indexOf(marker); require(start > 0 && wire.endsWith("}"));
        byte[] responseBytes = wire.substring(start + marker.length(), wire.length() - 1).getBytes(StandardCharsets.UTF_8);
        require(hash(responseBytes).equals(envelope.getString("response_sha256")) && envelope.getInt("version") == 2
            && envelope.getBoolean("complete") && plan.equals(envelope.getString("plan_id"))
            && request.equals(envelope.getJSONObject("execution").getString("request_id")));
        JSONObject window = envelope.getJSONObject("window");
        require(window.getLong("index") == 0 && window.getLong("start_frame") == 0 && window.getLong("end_frame") == 480000);
        JSONObject response = envelope.getJSONObject("response"); require(!response.has("segments") && response.getJSONObject("runtime").getBoolean("complete"));
        JSONObject failure = response.getJSONObject("failed_projection");
        require(failure.getInt("version") == 1 && "invalid_segment_evidence".equals(failure.getString("code")));
        JSONArray segments = failure.getJSONArray("engine_segments"), details = new JSONArray(); int zero = 0;
        for (int i = 0; i < segments.length(); ++i) {
            JSONObject segment = segments.getJSONObject(i); require(segment.getInt("index") == i);
            String hex = segment.getString("text_bytes_hex"); require(hex.matches("(?:[0-9a-f]{2})*"));
            byte[] text = new byte[hex.length() / 2];
            for (int n = 0; n < text.length; ++n) text[n] = (byte) Integer.parseInt(hex.substring(n * 2, n * 2 + 2), 16);
            long a = segment.getLong("t0_10ms"), b = segment.getLong("t1_10ms");
            if (a == b && text.length > 0) ++zero;
            details.put(new JSONObject().put("index", i).put("t0_10ms", a).put("t1_10ms", b)
                .put("text_bytes", text.length).put("text_sha256", hash(text)));
        }
        require(zero > 0);
        return new JSONObject().put("response_sha256_verified", true).put("failed_projection_version", 1)
            .put("nonempty_zero_width_segments", zero).put("segments", details);
    }

    private static JSONObject databaseHashes(File db) throws Exception {
        JSONObject out = new JSONObject();
        for (String[] pair : new String[][]{{"db", ""}, {"wal", "-wal"}, {"shm", "-shm"}}) {
            File f = new File(db.getPath() + pair[1]);
            out.put(pair[0], f.isFile() ? new JSONObject().put("bytes", f.length()).put("sha256", fileHash(f)) : JSONObject.NULL);
        }
        return out;
    }
    private static boolean same(JSONObject a, JSONObject b, String key) throws Exception { return a.get(key).toString().equals(b.get(key).toString()); }
    private static String fileHash(File file) throws Exception {
        MessageDigest digest = MessageDigest.getInstance("SHA-256");
        try (FileInputStream stream = new FileInputStream(file)) { byte[] buffer = new byte[65536]; int n; while ((n = stream.read(buffer)) != -1) digest.update(buffer, 0, n); }
        return hex(digest.digest());
    }
    private static String hash(byte[] bytes) throws Exception { return hex(MessageDigest.getInstance("SHA-256").digest(bytes)); }
    private static String hex(byte[] bytes) { StringBuilder s = new StringBuilder(); for (byte b : bytes) s.append(String.format(Locale.ROOT, "%02x", b & 255)); return s.toString(); }
    private static void require(boolean value) { if (!value) throw new IllegalStateException("projection_receipt_precondition_failed"); }
}
