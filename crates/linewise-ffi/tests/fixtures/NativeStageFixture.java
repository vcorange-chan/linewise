import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

/** Real host-JVM transport fixture; never an Android decoder/model substitute. */
public final class NativeStageFixture {
    private static final CountDownLatch ENTERED = new CountDownLatch(1);
    private static final CountDownLatch RELEASE = new CountDownLatch(1);
    private static final AtomicInteger ACTIVE = new AtomicInteger();
    private static final CountDownLatch CHUNK_CLOSE_ENTERED = new CountDownLatch(1);
    private static final CountDownLatch CHUNK_CLOSE_RELEASE = new CountDownLatch(1);
    private static volatile String chunkKey;
    private static volatile boolean chunkClosed;
    public static void beginChunkExecution(String key) { chunkKey=key; chunkClosed=false; }
    public static String prepareChunkSession(String input) { return "prepared:"+input; }
    public static String loadChunkSession(String input) { return "loaded:"+input; }
    public static String nextChunkSession(String input) { return "published:"+input; }
    public static String publishChunkManifest(String input) { return "manifest:"+input; }
    public static void cancelChunkSession(String key) { requireChunk(key); }
    public static void closeChunkSession(String key) throws InterruptedException {
        requireChunk(key); CHUNK_CLOSE_ENTERED.countDown();
        if (!CHUNK_CLOSE_RELEASE.await(10,TimeUnit.SECONDS)) throw new IllegalStateException("fixture close not released");
        chunkClosed=true;
    }
    public static void awaitChunkClosed(String key) { requireChunk(key); if(!chunkClosed) throw new IllegalStateException("not closed"); }
    public static void releaseChunkSession(String key) { requireChunk(key); if(!chunkClosed) throw new IllegalStateException("not closed"); chunkKey=null; }
    public static boolean awaitChunkCloseEntered() throws InterruptedException { return CHUNK_CLOSE_ENTERED.await(10,TimeUnit.SECONDS); }
    public static void releaseChunkClose() { CHUNK_CLOSE_RELEASE.countDown(); }
    private static void requireChunk(String key) { if(!key.equals(chunkKey)) throw new IllegalArgumentException("unknown chunk key"); }
    public static String executeStage(String input) throws InterruptedException {
        if (input.equals("throw")) throw new IllegalStateException("synthetic exception body must not cross transport");
        if (!input.equals("block")) return input;
        ACTIVE.incrementAndGet();
        try {
            ENTERED.countDown();
            if (!RELEASE.await(10, TimeUnit.SECONDS)) throw new IllegalStateException("fixture was not released");
            return "complete-response";
        } finally { ACTIVE.decrementAndGet(); }
    }
    public static boolean awaitEntered() throws InterruptedException { return ENTERED.await(10, TimeUnit.SECONDS); }
    public static int activeCount() { return ACTIVE.get(); }
    public static void release() { RELEASE.countDown(); }
    public static void cancelStage(String stageKey) {
        if (!stageKey.equals("same-original-stage-key")) throw new IllegalArgumentException("wrong fixture key");
        // An immediate acknowledgement does not release the still-running call.
    }
    public static void releaseStage(String stageKey) {
        if (!stageKey.equals("same-original-stage-key")) throw new IllegalArgumentException("wrong fixture key");
        if (ACTIVE.get() != 0) throw new IllegalStateException("native call is still active");
    }
}
