package dev.linewise.proof;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Context;
import android.os.Bundle;
import java.io.*;
import java.lang.reflect.*;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.*;
import java.util.zip.*;
import org.json.*;

/** Fixed-release component probe. Android/Java only: no linked Kotlin or app DTOs.
 * Reflects kept production methods; never creates a Flutter engine/workspace.
 * Synthetic Core permit is NOT production queue/FGS ownership acceptance. */
public final class CompleteWordsReleaseProbe extends Instrumentation {
    private Bundle options;
    @Override public void onCreate(Bundle args) { super.onCreate(args); options=args; start(); }
    private static void require(boolean valid,String code) { if(!valid) throw new IllegalStateException(code); }
    private static byte[] read(File file) throws Exception {
        require(file.length()>0 && file.length()<=16L*1024*1024,"bounded_json_required");
        ByteArrayOutputStream out=new ByteArrayOutputStream();
        try(InputStream in=new FileInputStream(file)) { byte[] b=new byte[65536]; int n; while((n=in.read(b))!=-1) out.write(b,0,n); }
        return out.toByteArray();
    }
    private static String hash(InputStream in) throws Exception {
        MessageDigest digest=MessageDigest.getInstance("SHA-256");
        try(InputStream source=in) { byte[] b=new byte[65536]; int n; while((n=source.read(b))!=-1) digest.update(b,0,n); }
        StringBuilder s=new StringBuilder(); for(byte b:digest.digest()) s.append(String.format(Locale.ROOT,"%02x",b&255)); return s.toString();
    }
    private static String hash(File f) throws Exception { return hash(new FileInputStream(f)); }
    private static boolean same(Object a,Object b) throws Exception {
        if(a instanceof JSONObject && b instanceof JSONObject) {
            JSONObject x=(JSONObject)a,y=(JSONObject)b; if(x.length()!=y.length()) return false;
            Iterator<String> keys=x.keys(); while(keys.hasNext()) {String k=keys.next();if(!y.has(k)||!same(x.get(k),y.get(k))) return false;} return true;
        }
        if(a instanceof JSONArray && b instanceof JSONArray) {
            JSONArray x=(JSONArray)a,y=(JSONArray)b; if(x.length()!=y.length()) return false;
            for(int i=0;i<x.length();i++) if(!same(x.get(i),y.get(i))) return false; return true;
        }
        return Objects.equals(a,b);
    }
    private static String runtimePath(Context ctx,ClassLoader loader) throws Exception {
        Class<?> dex=Class.forName("dalvik.system.BaseDexClassLoader");
        Method find=dex.getMethod("findLibrary",String.class);
        String path=(String)find.invoke(loader,"onnxruntime"); require(path!=null,"runtime_path_missing");
        return path;
    }
    private static String verifyRuntime(Context ctx,String path) throws Exception {
        int bang=path.indexOf("!/"); String sha;
        if(bang>=0) {
            File apk=new File(path.substring(0,bang)).getCanonicalFile();
            List<String> installed=new ArrayList<>(); installed.add(new File(ctx.getApplicationInfo().sourceDir).getCanonicalPath());
            String[] splits=ctx.getApplicationInfo().splitSourceDirs;
            if(splits!=null) for(String split:splits) installed.add(new File(split).getCanonicalPath());
            require(installed.contains(apk.getPath()),"runtime_outside_target_apk");
            String member=path.substring(bang+2);
            require(member.equals("lib/arm64-v8a/libonnxruntime.so")||member.equals("lib/x86_64/libonnxruntime.so"),"runtime_member_invalid");
            try(ZipFile zip=new ZipFile(apk)) {
                int count=0; Enumeration<? extends ZipEntry> entries=zip.entries(); while(entries.hasMoreElements()) if(entries.nextElement().getName().equals(member)) count++;
                require(count==1,"runtime_duplicate_member"); ZipEntry entry=zip.getEntry(member);
                require(entry!=null && entry.getMethod()==ZipEntry.STORED,"runtime_not_stored"); sha=hash(zip.getInputStream(entry));
            }
        } else {
            File file=new File(path).getCanonicalFile();
            require(file.getName().equals("libonnxruntime.so") && file.getParentFile().equals(new File(ctx.getApplicationInfo().nativeLibraryDir).getCanonicalFile()),"runtime_outside_target_libdir");
            sha=hash(file);
        }
        require(sha.equals("999ecfdb5b5a13e4097487773b6d71ce8a075408a237daab072e8f5e817bd78e")||sha.equals("e3e67500ac56271802355bad3a46dcfcb90ce6392d9c4793b5a2c48da0d2a4e9"),"runtime_pinned_hash_mismatch"); return sha;
    }
    @Override public void onStart() {
        Bundle result=new Bundle();
        try {
            Context ctx=getTargetContext(); ClassLoader loader=ctx.getClassLoader();
            File permit=new File(options.getString("permit")).getCanonicalFile(); File dir=permit.getParentFile();
            require(dir.getParentFile().equals(ctx.getExternalFilesDir(null).getCanonicalFile()) && dir.getName().matches("ctc-proof-[A-Za-z0-9_-]+"),"isolated_directory_required");
            JSONObject wrapper=new JSONObject(new String(read(permit),StandardCharsets.UTF_8));
            require(wrapper.getInt("version")==1,"wrapper_version"); JSONObject record=wrapper.getJSONObject("record"),key=record.getJSONObject("key"),request=record.getJSONObject("request"),op=request.getJSONObject("operation");
            String keyJson=wrapper.getString("stage_key_json"); require(same(key,new JSONObject(keyJson)),"key_changed");
            require(key.getJSONObject("worker").getString("owner_id").equals("synthetic-component-not-queue-authority"),"synthetic_owner_required");
            require(op.getString("kind").equals("align")&&op.getString("evaluation").equals("complete_words_v1"),"explicit_complete_words_required");
            File model=new File(op.getJSONObject("model").getString("path")),pcm=new File(op.getJSONObject("pcm").getString("path")),output=new File(record.getString("output_path"));
            for(File f:new File[]{model,pcm,output}) require(f.getPath().equals(f.getCanonicalPath())&&f.getParentFile().equals(dir),"canonical_isolated_path_required");
            require(!output.exists(),"output_already_exists");
            String modelSha=hash(model),pcmSha=hash(pcm); require(modelSha.equals(op.getJSONObject("model").getString("sha256"))&&pcmSha.equals(op.getJSONObject("pcm").getString("sha256")),"input_hash_mismatch");
            require(model.length()==op.getJSONObject("model").getLong("byte_len")&&pcm.length()==op.getJSONObject("pcm").getLong("byte_len"),"input_size_mismatch");
            Class<?> runner=Class.forName("dev.linewise.media.NativeStageRunner",false,loader);
            Method execute=runner.getDeclaredMethod("executeFixtureStage$android_app_release",String.class);
            Method release=runner.getDeclaredMethod("releaseStage",String.class); execute.setAccessible(true);release.setAccessible(true);
            Class<?> ctc=Class.forName("dev.linewise.media.LocalCtc",false,loader);Method configure=null;
            for(Method m:ctc.getDeclaredMethods()) if(m.getName().equals("configureRuntime")&&m.getParameterTypes().length==1) configure=m;
            require(configure!=null,"kept_configure_missing"); Class<?> function=configure.getParameterTypes()[0]; require(function.isInterface(),"function_interface_missing");
            Class<?> runtime=Class.forName(options.getString("runtimeClass","we"),false,loader);
            Constructor<?> constructor=runtime.getDeclaredConstructor(String.class,String.class);constructor.setAccessible(true);
            String runtimePath=runtimePath(ctx,loader),runtimeSha=verifyRuntime(ctx,runtimePath);
            JSONObject summary=new JSONObject().put("scope","fixed_release_jni_component_not_queue_acceptance").put("target_package",ctx.getPackageName()).put("runtime_sha256",runtimeSha).put("formal_workspace_opened",false).put("asr_or_api_run",false);
            String mode=options.getString("mode","preflight"); require(mode.equals("preflight")||mode.equals("run"),"mode_invalid");
            if(mode.equals("preflight")) {
                summary.put("model_loaded",false).put("preflight",true).put("function_class",function.getName()).put("runtime_class",runtime.getName());
                result.putString("stream","CTC_RELEASE_REFLECTION_PREFLIGHT_OK "+summary+"\n");finish(Activity.RESULT_OK,result);return;
            }
            // Only explicit mode=run may load ORT and dispatch one existing permit.
            System.load(runtimePath); final Object runtimeValue=constructor.newInstance(runtimePath,runtimeSha);
            Object proxy=Proxy.newProxyInstance(loader,new Class<?>[]{function},(obj,method,args)->{
                if(method.getDeclaringClass()==Object.class) {
                    if(method.getName().equals("hashCode")) return System.identityHashCode(obj);
                    if(method.getName().equals("equals")) return obj==args[0]; return "fixed-release-runtime-provider";
                }
                require(method.getParameterTypes().length==0,"unexpected_runtime_callback"); return runtimeValue;
            });
            configure.setAccessible(true);configure.invoke(ctc.getField("INSTANCE").get(null),proxy);
            JSONObject outcome;
            try { outcome=new JSONObject((String)execute.invoke(runner.getField("INSTANCE").get(null),wrapper.toString())); }
            finally { release.invoke(null,keyJson); }
            require(outcome.getString("status").equals("exited")&&outcome.getString("outcome").equals("artifact"),"native_exit_or_artifact_failed:"+outcome.optString("code"));
            JSONObject artifact=outcome.getJSONObject("artifact");require(artifact.getString("path").equals(output.getPath())&&artifact.getLong("byte_len")==output.length()&&artifact.getString("sha256").equals(hash(output)),"artifact_changed");
            JSONObject envelope=new JSONObject(new String(read(output),StandardCharsets.UTF_8));
            require(envelope.getString("format").equals("linewise-native-alignment-evaluation-v1")&&same(envelope.getJSONObject("key"),key)&&same(envelope.getJSONObject("request"),request),"envelope_binding_changed");
            JSONObject report=envelope.getJSONObject("complete_evaluation"),binding=report.getJSONObject("binding");
            require(binding.getString("model_sha256").equals(modelSha)&&binding.getJSONObject("pcm").getString("sha256").equals(pcmSha)&&same(binding.getJSONArray("sentences"),op.getJSONArray("sentences")),"report_binding_changed");
            require(report.getJSONArray("words").length()>0&&envelope.getJSONObject("strict_response").getString("status").equals("aligned"),"complete_alignment_not_usable");
            require(hash(model).equals(modelSha)&&hash(pcm).equals(pcmSha),"original_files_changed");
            summary.put("actual_native_exit",true).put("strict_status","aligned").put("report_words",report.getJSONArray("words").length()).put("artifact_sha256",hash(output)).put("artifact_bytes",output.length()).put("original_files_unchanged",true);
            result.putString("stream","LOCAL_CTC_COMPLETE_WORDS_COMPONENT_OK "+summary+"\n");finish(Activity.RESULT_OK,result);
        } catch(Throwable failure) {
            StringBuilder chain=new StringBuilder();Throwable f=failure;for(int i=0;i<5&&f!=null;i++,f=f.getCause()) chain.append(f.getClass().getName()).append(":").append(f.getMessage()).append(" | ");
            result.putString("stream","CTC_RELEASE_COMPONENT_FAILED "+chain+"\n");finish(Activity.RESULT_CANCELED,result);
        }
    }
}
