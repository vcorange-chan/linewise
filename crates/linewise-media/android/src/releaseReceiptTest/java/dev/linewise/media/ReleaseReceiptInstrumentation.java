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
import java.util.Locale;

/** Test-APK only. No product-class references, native calls, dispatch, or writable DB. */
public final class ReleaseReceiptInstrumentation extends Instrumentation {
    private static final String PACKAGE = "dev.linewise.linewise_app";
    private static final String REQUEST = "01a14b24-9429-7b36-9938-7d51d077fd41";
    private static final String APK = "2c4af3b2a1e6f9bcb72e5d9c687ba3b1073ee2e15f66bdb715acbc8664912cc1";
    private static final String CERT = "90672631504565476d74bae8f51b0a2d791a8aedefa7b71c80c8e0653dfe212c";

    @Override public void onCreate(Bundle arguments) { super.onCreate(arguments); start(); }

    @Override public void onStart() {
        JSONObject report = new JSONObject();
        Bundle result = new Bundle();
        int status = Activity.RESULT_CANCELED;
        try {
            ApplicationInfo app = getTargetContext().getApplicationInfo();
            require(PACKAGE.equals(getTargetContext().getPackageName()));
            require(Process.myUid() == app.uid);
            require((app.flags & ApplicationInfo.FLAG_DEBUGGABLE) == 0);
            require(app.className == null || "android.app.Application".equals(app.className));
            require(APK.equals(fileHash(new File(app.sourceDir))));
            PackageInfo info = getTargetContext().getPackageManager().getPackageInfo(
                PACKAGE, PackageManager.GET_SIGNING_CERTIFICATES);
            Signature[] signatures = info.signingInfo.getApkContentsSigners();
            require(signatures.length == 1 && CERT.equals(hash(signatures[0].toByteArray())));
            report.put("target_apk_sha256", APK).put("target_debuggable", false)
                .put("target_uid", app.uid).put("instrumentation_pid", Process.myPid())
                .put("target_signature_verified", true).put("request_id", REQUEST);

            File root = getTargetContext().getFilesDir().getCanonicalFile();
            File database = new File(root, "workspace/linewise.sqlite");
            JSONObject before = databaseHashes(database);
            JSONObject artifactsBefore = new JSONObject();
            JSONObject artifactsAfter = new JSONObject();
            try (SQLiteDatabase db = SQLiteDatabase.openDatabase(database.getPath(), null,
                SQLiteDatabase.OPEN_READONLY | SQLiteDatabase.NO_LOCALIZED_COLLATORS)) {
                require(db.isReadOnly());
                try (Cursor row = db.rawQuery("SELECT state,stage,revision,generation,failure FROM processing_jobs WHERE request_id=?",
                    new String[]{REQUEST})) {
                    require(row.moveToFirst());
                    JSONObject job = new JSONObject().put("state", row.getString(0))
                        .put("stage", row.getString(1)).put("revision", row.getLong(2))
                        .put("generation", row.getLong(3));
                    require("needs_manual".equals(row.getString(0)) && "asr".equals(row.getString(1)));
                    if (!row.isNull(4)) {
                        JSONObject failure = new JSONObject(new String(row.getBlob(4), StandardCharsets.UTF_8));
                        String code = failure.getString("code");
                        require(code.matches("[A-Za-z0-9_.:-]{1,256}"));
                        job.put("failure_kind", failure.getString("kind")).put("failure_code", code)
                            .put("failure_blob_sha256", hash(row.getBlob(4)));
                    }
                    report.put("job", job); require(!row.moveToNext());
                }
                String planId;
                JSONObject planInput;
                try (Cursor row = db.rawQuery("SELECT plan_id,next_index,next_frame,revision,manifest,chain_hash,plan,plan_hash FROM asr_plans WHERE request_id=?",
                    new String[]{REQUEST})) {
                    require(row.moveToFirst()); planId = row.getString(0);
                    require(hash(row.getBlob(6)).equals(row.getString(7)));
                    planInput = new JSONObject(new String(row.getBlob(6), StandardCharsets.UTF_8));
                    report.put("plan", new JSONObject().put("plan_id", planId)
                        .put("next_index", row.getLong(1)).put("next_frame", row.getLong(2))
                        .put("revision", row.getLong(3)).put("manifest_present", !row.isNull(4))
                        .put("chain_hash", row.getString(5)));
                    require(!row.moveToNext());
                }
                String parent = null;
                JSONArray stages = new JSONArray();
                try (Cursor rows = db.rawQuery("SELECT stage_id,attempt,state,record,record_hash,output_path FROM native_stages WHERE request_id=? ORDER BY attempt,stage_id",
                    new String[]{REQUEST})) {
                    while (rows.moveToNext()) {
                        byte[] bytes = rows.getBlob(3); require(hash(bytes).equals(rows.getString(4)));
                        JSONObject record = new JSONObject(new String(bytes, StandardCharsets.UTF_8));
                        JSONObject stage = new JSONObject().put("stage_id", rows.getString(0))
                            .put("attempt", rows.getLong(1)).put("state", rows.getString(2))
                            .put("record_hash", rows.getString(4));
                        stages.put(stage);
                        JSONObject operation = record.getJSONObject("request").getJSONObject("operation");
                        if ("transcribe".equals(operation.optString("kind"))) {
                            File output = new File(rows.getString(5)).getCanonicalFile();
                            require(output.getPath().startsWith(root.getPath() + File.separator));
                            require(parent == null); parent = output.getParent();
                            File pcm = new File(operation.getJSONObject("pcm").getString("path")).getCanonicalFile();
                            File model = new File(operation.getJSONObject("model").getString("path")).getCanonicalFile();
                            require(pcm.getPath().startsWith(root.getPath() + File.separator)
                                && model.getPath().startsWith(root.getPath() + File.separator));
                            String pcmBefore = fileHash(pcm), modelBefore = fileHash(model);
                            require(pcmBefore.equals(planInput.getString("source_pcm_hash"))
                                && modelBefore.equals(planInput.getString("model_hash"))
                                && pcmBefore.equals(operation.getJSONObject("pcm").getString("sha256"))
                                && modelBefore.equals(operation.getJSONObject("model").getString("sha256")));
                            JSONObject binding = pcmWindow(pcm).put("pcm_file_sha256", pcmBefore)
                                .put("model_file_sha256", modelBefore)
                                .put("engine_recipe_hash", planInput.getString("engine_recipe_hash"))
                                .put("language", planInput.getString("language"))
                                .put("context_policy", planInput.getString("context_policy"));
                            require(fileHash(pcm).equals(pcmBefore) && fileHash(model).equals(modelBefore));
                            binding.put("model_and_pcm_content_unchanged", true);
                            report.put("original_window_94_input_binding", binding);
                        }
                    }
                }
                report.put("native_stages", stages); require(parent != null);
                JSONArray chunks = new JSONArray(); int accepted = 0;
                try (Cursor rows = db.rawQuery("SELECT chunk_index,accepted,raw,raw_hash,receipt,receipt_hash FROM asr_chunks WHERE plan_id=? ORDER BY chunk_index",
                    new String[]{planId})) {
                    while (rows.moveToNext()) {
                        long index = rows.getLong(0); byte[] raw = rows.getBlob(2);
                        require(index == chunks.length() && hash(raw).equals(rows.getString(3)));
                        require(hash(rows.getBlob(4)).equals(rows.getString(5)));
                        boolean ok = rows.getInt(1) != 0; if (ok) accepted++;
                        JSONObject chunk = new JSONObject().put("index", index).put("accepted", ok)
                            .put("raw_bytes", raw.length).put("raw_sha256", rows.getString(3))
                            .put("receipt_sha256", rows.getString(5));
                        File published = new File(parent, String.format(Locale.ROOT, "chunk-%06d.json", index));
                        chunk.put("published_file_exists", published.isFile());
                        if (published.isFile()) {
                            String digest = fileHash(published); artifactsBefore.put(published.getName(), digest);
                            chunk.put("published_matches_db_raw", digest.equals(rows.getString(3)));
                        }
                        if (!ok || index == 94) chunk.put("response_statistics", statistics(raw));
                        chunks.put(chunk);
                    }
                }
                report.put("chunks", chunks).put("raw_count", chunks.length()).put("accepted_count", accepted);
                File last = new File(parent, "chunk-000094.json");
                if (last.isFile()) {
                    String digest = fileHash(last); artifactsBefore.put(last.getName(), digest);
                    report.put("published_94", new JSONObject().put("sha256", digest)
                        .put("bytes", last.length()).put("statistics", statistics(readBounded(last))));
                }
                for (java.util.Iterator<String> names = artifactsBefore.keys(); names.hasNext();) {
                    String name = names.next(); artifactsAfter.put(name, fileHash(new File(parent, name)));
                }
            }
            JSONObject after = databaseHashes(database);
            report.put("db_files_before", before).put("db_files_after", after)
                .put("db_and_WAL_content_unchanged", same(before, after, "db") && same(before, after, "wal"))
                .put("shm_unchanged", same(before, after, "shm"))
                .put("published_raw_before", artifactsBefore).put("published_raw_after", artifactsAfter)
                .put("published_raw_content_unchanged", artifactsBefore.toString().equals(artifactsAfter.toString()));
            require(same(before, after, "db") && same(before, after, "wal"));
            require(artifactsBefore.toString().equals(artifactsAfter.toString()));
            require(APK.equals(fileHash(new File(app.sourceDir))));
            status = Activity.RESULT_OK; report.put("read_only_diagnostic_passed", true);
        } catch (Throwable error) {
            try { report.put("read_only_diagnostic_passed", false).put("error_type", error.getClass().getName()); }
            catch (Exception ignored) { }
        }
        result.putString("stream", "RELEASE_RECEIPT_READ_ONLY " + report + "\n");
        finish(status, result);
    }

    private static JSONObject statistics(byte[] raw) throws Exception {
        JSONObject envelope = new JSONObject(new String(raw, StandardCharsets.UTF_8));
        JSONObject response = envelope.getJSONObject("response");
        JSONArray segments = response.optJSONArray("segments");
        JSONObject out = new JSONObject().put("version", envelope.optInt("version", -1))
            .put("complete", envelope.optBoolean("complete", false)).put("segments_present", segments != null)
            .put("response_sha256_declared", envelope.optString("response_sha256", ""));
        JSONArray details = new JSONArray(); int badSegments = 0, badWords = 0, wordCount = 0, overlapWords = 0;
        for (int i = 0; segments != null && i < segments.length(); i++) {
            JSONObject s = segments.getJSONObject(i); double start = s.optDouble("start", Double.NaN), end = s.optDouble("end", Double.NaN);
            if (!Double.isFinite(start) || !Double.isFinite(end) || end <= start || start < 0 || end > 30.001) badSegments++;
            String text = s.optString("text", "");
            JSONObject item = new JSONObject().put("index", i).put("start", finite(start)).put("end", finite(end))
                .put("text_empty_after_trim", text.trim().isEmpty()).put("text_utf8_bytes", text.getBytes(StandardCharsets.UTF_8).length)
                .put("text_sha256", hash(text.getBytes(StandardCharsets.UTF_8)));
            JSONArray words = s.optJSONArray("words"); double previousEnd = start;
            JSONArray intervals = new JSONArray();
            for (int w = 0; words != null && w < words.length(); w++) {
                JSONObject word = words.getJSONObject(w); double a = word.optDouble("start", Double.NaN), b = word.optDouble("end", Double.NaN);
                wordCount++;
                if (!Double.isFinite(a) || !Double.isFinite(b) || b <= a || a < start || b > end) badWords++;
                if (a < previousEnd) overlapWords++; previousEnd = b;
                intervals.put(new JSONArray().put(finite(a)).put(finite(b)));
            }
            item.put("word_intervals", intervals); details.put(item);
        }
        out.put("segments", details).put("invalid_segment_intervals", badSegments).put("word_count", wordCount)
            .put("invalid_word_intervals", badWords).put("overlapping_words", overlapWords);
        JSONObject runtime = response.optJSONObject("runtime");
        if (runtime != null) {
            JSONObject safe = new JSONObject();
            for (java.util.Iterator<String> keys = runtime.keys(); keys.hasNext();) {
                String key = keys.next(); Object value = runtime.get(key);
                if (value instanceof Number || value instanceof Boolean) safe.put(key, value);
            }
            out.put("runtime_numeric_flags", safe);
        }
        return out;
    }
    private static Object finite(double n) { return Double.isFinite(n) ? n : JSONObject.NULL; }
    private static JSONObject pcmWindow(File pcm) throws Exception {
        try (RandomAccessFile input = new RandomAccessFile(pcm, "r")) {
            byte[] header = new byte[12]; input.readFully(header);
            require(new String(header, 0, 4, StandardCharsets.US_ASCII).equals("RIFF")
                && new String(header, 8, 4, StandardCharsets.US_ASCII).equals("WAVE"));
            long containerEnd = unsigned32(header, 4) + 8, dataOffset = -1, dataSize = 0;
            int channels = 0, rate = 0, bits = 0;
            require(containerEnd <= input.length());
            while (input.getFilePointer() + 8 <= containerEnd) {
                byte[] chunk = new byte[8]; input.readFully(chunk);
                long size = unsigned32(chunk, 4), offset = input.getFilePointer();
                require(offset + size <= containerEnd);
                String kind = new String(chunk, 0, 4, StandardCharsets.US_ASCII);
                if (kind.equals("fmt ")) {
                    require(size >= 16); byte[] format = new byte[16]; input.readFully(format);
                    ByteBuffer f = ByteBuffer.wrap(format).order(ByteOrder.LITTLE_ENDIAN);
                    require(Short.toUnsignedInt(f.getShort()) == 1);
                    channels = Short.toUnsignedInt(f.getShort()); rate = f.getInt();
                    bits = Short.toUnsignedInt(f.getShort(14));
                } else if (kind.equals("data")) {
                    require(dataOffset < 0); dataOffset = offset; dataSize = size;
                }
                input.seek(offset + size + size % 2);
            }
            require(channels == 1 && rate == 16000 && bits == 16 && dataOffset >= 0
                && dataSize == 230398396L * 2);
            long start = 45120000L, end = 45600000L, bytes = (end - start) * 2;
            input.seek(dataOffset + start * 2);
            MessageDigest digest = MessageDigest.getInstance("SHA-256"); byte[] buffer = new byte[65536];
            for (long remaining = bytes; remaining > 0;) {
                int n = input.read(buffer, 0, (int) Math.min(remaining, buffer.length)); require(n > 0);
                digest.update(buffer, 0, n); remaining -= n;
            }
            return new JSONObject().put("index", 94).put("start_frame", start).put("end_frame", end)
                .put("sample_rate", rate).put("channels", channels).put("bits", bits)
                .put("total_frames", dataSize / 2).put("payload_bytes", bytes)
                .put("payload_sha256", hex(digest.digest()));
        }
    }
    private static long unsigned32(byte[] bytes, int offset) {
        return Integer.toUnsignedLong(ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).getInt(offset));
    }
    private static byte[] readBounded(File file) throws Exception {
        require(file.length() > 0 && file.length() <= 16 * 1024 * 1024);
        byte[] bytes = new byte[(int) file.length()];
        try (java.io.DataInputStream in = new java.io.DataInputStream(new FileInputStream(file))) { in.readFully(bytes); }
        return bytes;
    }
    private static JSONObject databaseHashes(File db) throws Exception {
        JSONObject result = new JSONObject();
        for (String[] part : new String[][]{{"db", ""}, {"wal", "-wal"}, {"shm", "-shm"}}) {
            File file = new File(db.getPath() + part[1]);
            result.put(part[0], file.isFile() ? new JSONObject().put("bytes", file.length()).put("sha256", fileHash(file)) : JSONObject.NULL);
        }
        return result;
    }
    private static boolean same(JSONObject a, JSONObject b, String key) throws Exception { return a.get(key).toString().equals(b.get(key).toString()); }
    private static String fileHash(File file) throws Exception {
        MessageDigest digest = MessageDigest.getInstance("SHA-256");
        try (FileInputStream in = new FileInputStream(file)) {
            byte[] buffer = new byte[65536]; int n; while ((n = in.read(buffer)) != -1) digest.update(buffer, 0, n);
        }
        return hex(digest.digest());
    }
    private static String hash(byte[] bytes) throws Exception { return hex(MessageDigest.getInstance("SHA-256").digest(bytes)); }
    private static String hex(byte[] bytes) { StringBuilder s = new StringBuilder(); for (byte b : bytes) s.append(String.format(Locale.ROOT, "%02x", b & 255)); return s.toString(); }
    private static void require(boolean value) { if (!value) throw new IllegalStateException("read_only_receipt_precondition_failed"); }
}
