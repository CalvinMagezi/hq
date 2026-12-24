package example.hq.spike;

/**
 * Ends a loop's wait early. A background loop waits on it for its usual time; whoever knows that something changed rings it, and
 * the loop looks at once. A ring that comes while the loop is busy is kept, so its next wait ends at once; many rings are one.
 */
public final class Bell {
    private boolean rung;

    public synchronized void ring() {
        rung = true;
        notifyAll();
    }

    /** Forgets a ring nobody waited for. */
    public synchronized void clear() {
        rung = false;
    }

    /** Waits up to {@code ms}, or until rung. True when it was rung. */
    public synchronized boolean await(long ms) throws InterruptedException {
        long end = System.nanoTime() + ms * 1_000_000L;
        while (!rung) {
            long left = (end - System.nanoTime()) / 1_000_000L;
            if (left <= 0) return false;
            wait(left);
        }
        rung = false;
        return true;
    }
}
