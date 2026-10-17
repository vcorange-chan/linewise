import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

/** Real host-JVM transport fixture; never an Android decoder/model substitute. */
public final class NativeStageFixture {
    private static final CountDownLatch ENTERED = new CountDownLatch(1);
    private static final CountDownLatch RELEASE = new CountDownLatch(1);
    private static final AtomicInteger ACTIVE = new AtomicInteger();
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
