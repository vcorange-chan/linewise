package dev.linewise.media;

import java.io.File;
import java.nio.file.Files;
import java.nio.file.Path;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.Locale;
import org.json.JSONObject;

/** Host controls only: no Instrumentation instance, database, device or model. */
public final class ProjectionReceiptTest {
    private static int cases;
    private static void require(boolean value) { if (!value) throw new AssertionError("Control failed"); }
    private static void refuses(Method method, Object... args) throws Exception {
        try { method.invoke(null, args); throw new AssertionError("Unsafe read admitted"); }
        catch (InvocationTargetException error) { require(error.getCause() instanceof IllegalStateException); }
        ++cases;
    }
    private static String hash(String value) throws Exception {
        StringBuilder out = new StringBuilder();
        for (byte b : MessageDigest.getInstance("SHA-256").digest(value.getBytes(StandardCharsets.UTF_8))) out.append(String.format(Locale.ROOT, "%02x", b & 255));
        return out.toString();
    }
    private static byte[] envelope(String response) throws Exception {
        return ("{\"version\":2,\"plan_id\":\"plan\",\"execution\":{\"request_id\":\"new\"},"
            + "\"window\":{\"index\":0,\"start_frame\":0,\"end_frame\":480000},\"complete\":true,"
            + "\"response_sha256\":\"" + hash(response) + "\",\"response\":" + response + "}").getBytes(StandardCharsets.UTF_8);
    }
    public static void main(String[] args) throws Exception {
        Class<?> type = Class.forName("dev.linewise.media.ProjectionReceiptInstrumentation");
        Method arguments = type.getDeclaredMethod("validateArguments", String.class, String.class, String.class); arguments.setAccessible(true);
        String sha = "a".repeat(64), next = "019a0000-0000-7000-8000-000000009991";
        arguments.invoke(null, sha, "needs_manual", null); ++cases;
        arguments.invoke(null, sha, "cancelled", null); ++cases;
        arguments.invoke(null, sha, "cancelled", next); ++cases;
        refuses(arguments, "short", "needs_manual", null);
        refuses(arguments, sha, "active", null);
        refuses(arguments, sha, "needs_manual", next);
        refuses(arguments, sha, "cancelled", "not-a-uuid");
        refuses(arguments, sha, "cancelled", "01a14b24-9429-7b36-9938-7d51d077fd41");
        Method statistics = type.getDeclaredMethod("failedProjection", byte[].class, String.class, String.class); statistics.setAccessible(true);
        String response = "{\"language\":\"en\",\"runtime\":{\"complete\":true},\"failed_projection\":{\"version\":1,\"code\":\"invalid_segment_evidence\",\"engine_segments\":[{\"index\":0,\"t0_10ms\":700,\"t1_10ms\":700,\"text_bytes_hex\":\"ffc300\"}]}}";
        JSONObject stats = (JSONObject) statistics.invoke(null, envelope(response), "new", "plan");
        require(stats.getInt("nonempty_zero_width_segments") == 1);
        JSONObject segment = stats.getJSONArray("segments").getJSONObject(0);
        require(segment.getInt("text_bytes") == 3 && !segment.has("text_bytes_hex") && !segment.has("text")); ++cases;
        refuses(statistics, envelope(response), "different", "plan");
        refuses(statistics, envelope(response), "new", "different");
        refuses(statistics, envelope(response.replace("ffc300", "xx")), "new", "plan");
        refuses(statistics, envelope(response.replace("\"t1_10ms\":700", "\"t1_10ms\":701")), "new", "plan");
        refuses(statistics, envelope(response.replace("{\"language\"", "{\"segments\":[],\"language\"")), "new", "plan");
        byte[] altered = new String(envelope(response), StandardCharsets.UTF_8).replace("\"end_frame\":480000", "\"end_frame\":480001").getBytes(StandardCharsets.UTF_8);
        refuses(statistics, altered, "new", "plan");
        byte[] changedBody = new String(envelope(response), StandardCharsets.UTF_8).replace("ffc300", "ffc301").getBytes(StandardCharsets.UTF_8);
        refuses(statistics, changedBody, "new", "plan");
        require(args.length == 4);
        File root = new File(args[0]), clip = new File(args[1]), model = new File(args[2]);
        Path scratch = Path.of(args[3]);
        Method binding = type.getDeclaredMethod("inputBinding", File.class, JSONObject.class, JSONObject.class); binding.setAccessible(true);
        Method fileHash = type.getDeclaredMethod("fileHash", File.class); fileHash.setAccessible(true);
        String pcmHash = (String) fileHash.invoke(null, clip), modelHash = (String) fileHash.invoke(null, model);
        JSONObject operation = new JSONObject().put("pcm", new JSONObject().put("path", clip.getPath()).put("sha256", pcmHash))
            .put("model", new JSONObject().put("path", model.getPath()).put("sha256", modelHash));
        JSONObject plan = new JSONObject().put("model_hash", modelHash).put("source_pcm_hash", pcmHash);
        JSONObject input = (JSONObject) binding.invoke(null, root, operation, plan);
        require(input.getLong("total_frames") == 480000 && input.getInt("bits") == 16
            && input.getString("payload_sha256").equals("040efdd1579cea1bc72034e84e775b6dfed88c5823f276ac993f908f14d5ed01")); ++cases;
        Path wrongModel = scratch.resolve("wrong-model.bin"); Files.write(wrongModel, new byte[]{1});
        JSONObject changedModel = new JSONObject(operation.toString()).put("model", new JSONObject().put("path", wrongModel.toString())
            .put("sha256", fileHash.invoke(null, wrongModel.toFile())));
        refuses(binding, root, changedModel, plan);
        JSONObject badPlan = new JSONObject(plan.toString()).put("model_hash", "a".repeat(64));
        refuses(binding, root, operation, badPlan);
        byte[] pcm = Files.readAllBytes(clip.toPath()); pcm[pcm.length - 1] ^= 1;
        Path wrongPcm = scratch.resolve("wrong-pcm.wav"); Files.write(wrongPcm, pcm);
        String wrongPcmHash = (String) fileHash.invoke(null, wrongPcm.toFile());
        JSONObject changedPcm = new JSONObject(operation.toString()).put("pcm", new JSONObject().put("path", wrongPcm.toString()).put("sha256", wrongPcmHash));
        refuses(binding, root, changedPcm, plan);
        JSONObject changedPlan = new JSONObject(plan.toString()).put("source_pcm_hash", wrongPcmHash);
        refuses(binding, root, changedPcm, changedPlan);
        System.out.println("PROJECTION_RECEIPT_HOST_OK cases=" + cases + " device=false models=0");
    }
}
