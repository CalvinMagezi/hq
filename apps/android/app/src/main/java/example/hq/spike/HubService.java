package example.hq.spike;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.Bundle;
import android.os.IBinder;
import android.os.ResultReceiver;
import android.os.SystemClock;
import android.util.Log;
import example.hq.spike.bridge.BridgeSupervisor;
import example.hq.spike.update.Updater;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.Supplier;

/** Keeps `hq` and, when the owner supplied a Caddyfile, Caddy running as children of this app, and turns unread HQ notifications into Android ones. */
public class HubService extends Service {
    static final String TAG = "HQHUB";
    static final String CHANNEL = AlertPoster.HUB;
    public static final int PORT = BuildConfig.HQ_PORT;
    private static final int NOTIFICATION_ID = 1;
    private static final long BACKOFF_MIN_MS = 2_000;
    private static final long BACKOFF_MAX_MS = 60_000;
    private static final long STABLE_RUN_MS = 60_000;
    private static final long FORCE_STOP_AFTER_MS = 20_000;
    private static final long MAX_LOG_BYTES = 5L << 20;
    private static final long RECOVER_MIN_GAP_MS = 5 * 60 * 1000L;
    private static final long NOTICE_LOOK_MS = 2_000;
    /** With the screen away the notice is looked at once a minute, or at once when the connection state moves ({@link #wakeNotice}). */
    private static final long NOTICE_LOOK_AWAY_MS = 60_000;
    private static final String SIGN_IN_MARK = "#token=";
    private static final long MODE_FILE_MAX_BYTES = 64;

    private static final Object LOCK = new Object();
    private static final AtomicBoolean started = new AtomicBoolean(false);
    // A supervisor from before a stop must not outlive it if the service starts again meanwhile.
    private static final AtomicInteger generation = new AtomicInteger();
    private static volatile Process hqProc;
    /** hq was stopped on purpose (a new run mode or token), so its exit is not a crash and the next start is not delayed. */
    private static volatile boolean restartAsked;
    /** The run mode the hq child was started with, so a switch that raced a start can be seen and repeated. */
    private static volatile boolean childActive;
    /** True while hq's start is being got ready (the engine check, the web pages), before there is a process to see. */
    private static volatile boolean preparing;
    private static volatile Process caddyProc;
    /** Ends the wait between a crash of hq and its next start: the owner pressed Start, or changed what may have made it crash. */
    private static final Bell START = new Bell();
    /** While true the supervisor does not start hq: a restore is replacing the vault it would hold open. */
    /** How many callers hold hq stopped (a restore, the moved-phone check, a safe-mode copy); hq starts again at zero. */
    private static final java.util.concurrent.atomic.AtomicInteger holds = new java.util.concurrent.atomic.AtomicInteger();
    private static final java.util.concurrent.atomic.AtomicBoolean copyHolding = new java.util.concurrent.atomic.AtomicBoolean();

    private static boolean held() {
        return holds.get() > 0;
    }
    private static final long HELD_POLL_MS = 1_000;

    /** The notification glyph, looked up by name because the build makes no R class. */
    public static int statIcon(Context c) {
        int id = c.getResources().getIdentifier("ic_stat_agenthq", "drawable", c.getPackageName());
        return id != 0 ? id : android.R.drawable.stat_notify_sync;
    }

    public static String token(Context c) {
        return SecretStore.webToken(c);
    }

    private static final AtomicLong lastRecovery = new AtomicLong(-RECOVER_MIN_GAP_MS);
    private static final java.util.concurrent.CopyOnWriteArraySet<Runnable> tokenListeners = new java.util.concurrent.CopyOnWriteArraySet<>();

    /** A visible web page asks to hear when the token is replaced, so it can sign in again with the new one. Each page adds its own and removes only that one. */
    public static void addTokenListener(Runnable r) {
        tokenListeners.add(r);
    }

    public static void removeTokenListener(Runnable r) {
        tokenListeners.remove(r);
    }

    /**
     * The owner chose "Sign out everywhere", which signs out the token this app gave hq as well. Seals a new
     * one and stops hq so its supervisor starts it again with the new token. Done at most once in
     * RECOVER_MIN_GAP_MS, so a 401 with another cause cannot make hq restart over and over.
     */
    public static void recoverToken(Context c) {
        recoverToken(c, false);
    }

    /**
     * [force] is for a deliberate sign-out of everything: the app caused the 401, so the five minute guard against a loop does not apply.
     * Any other 401 counts only once the server that sent it has proved it is this phone's hq: another app holding the port could
     * answer 401 to get a new token minted and sent to it too. Blocks on the network; never call it on the main thread.
     */
    public static void recoverToken(Context c, boolean force) {
        long now = SystemClock.elapsedRealtime();
        long last = lastRecovery.get();
        if (!force && now - last < RECOVER_MIN_GAP_MS) return;
        if (!force) {
            boolean proven;
            try {
                proven = ServerProof.proveNow(ServerProof.localBase(), token(c));
            } catch (RuntimeException e) {
                proven = false;
            }
            if (!proven) {
                Log.w(TAG, "a 401 came from a server that did not prove it is hq; the token is kept");
                return;
            }
            if (!lastRecovery.compareAndSet(last, now)) return;
        }
        if (force) lastRecovery.set(now);
        try {
            SecretStore.replaceWebToken(c);
            Log.w(TAG, "web token was signed out, replaced it and restarting hq");
            restartHq();
            for (Runnable heard : tokenListeners) {
                try { heard.run(); } catch (RuntimeException e) { Log.w(TAG, "a token listener failed: " + e); }
            }
        } catch (RuntimeException e) {
            lastRecovery.set(last);
            Log.e(TAG, "could not replace the web token: " + e);
        }
    }

    /**
     * Stops the hq child so its supervisor starts it again, which reads files/mode and the token again. Only hq: the
     * service, Caddy and the alerts thread keep running. Callers write the new mode first.
     */
    public static void restartHq() {
        synchronized (LOCK) {
            Process p = hqProc;
            if (p == null || !p.isAlive()) {
                START.ring();
                return;
            }
            restartAsked = true;
            p.destroy();
            // hq shuts down in about ten seconds; one that has not gone by then is killed, or the old mode would keep running.
            Thread killer = new Thread(() -> {
                try {
                    if (!p.waitFor(FORCE_STOP_AFTER_MS, TimeUnit.MILLISECONDS)) p.destroyForcibly();
                } catch (InterruptedException ignored) {
                    Thread.currentThread().interrupt();
                }
            }, "hq-stop");
            killer.setDaemon(true);
            killer.start();
        }
    }

    /**
     * Starts hq now if it is not running. After a crash its supervisor waits up to a minute before the next try, so a broken hq does not
     * run the battery down; somebody who presses Start is not made to sit that out. Does nothing to an hq that runs.
     */
    public static void startNow() {
        if (!hqAlive()) START.ring();
    }

    /** Records the owner's choice of run mode and restarts hq so it applies. Throws if the mode file cannot be written, and then nothing restarts. */
    public static void switchMode(Context c, boolean active) throws IOException {
        HubConfig.writeMode(new File(c.getFilesDir(), "mode").toPath(), active);
        restartHq();
    }

    /**
     * Stops hq and keeps it stopped until [releaseHq], so the vault can be replaced. Blocks until the child has
     * ended (at most about 25 s); call it off the main thread. Returns false if it could not be stopped.
     */
    public static boolean holdHq() {
        holds.incrementAndGet();
        restartHq();
        Process p = hqProc;
        if (p == null) return true;
        try {
            if (!p.waitFor(FORCE_STOP_AFTER_MS + 5_000, TimeUnit.MILLISECONDS)) {
                releaseHq();
                return false;
            }
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            releaseHq();
            return false;
        }
        return true;
    }

    /** Gives back one hold; the supervisor starts hq again, with what is stored by then, once none is left. */
    public static void releaseHq() {
        holds.updateAndGet(n -> Math.max(0, n - 1));
    }

    /** Asked by the safe-mode screen, which runs in its own process, to stop hq while the database files are copied. */
    public static final String ACTION_COPY_HOLD = "example.hq.spike.COPY_HOLD";
    public static final String ACTION_COPY_RELEASE = "example.hq.spike.COPY_RELEASE";
    public static final String EXTRA_REPLY = "reply";
    /** The answers sent back to the screen: hq is held, hq was not running so nothing needed holding, hq would not stop. */
    public static final int COPY_HELD = 0;
    public static final int COPY_NOT_RUNNING = 1;
    public static final int COPY_FAILED = 2;
    /** A copy never keeps hq stopped longer than this, whatever happens to the screen. */
    private static final long COPY_HOLD_MAX_MS = 25_000;
    private static Thread copyTimer;

    private void copyHold(Intent intent, int startId) {
        ResultReceiver reply = Build.VERSION.SDK_INT >= 33
                ? intent.getParcelableExtra(EXTRA_REPLY, ResultReceiver.class) : intent.getParcelableExtra(EXTRA_REPLY);
        if (!started.get()) {
            if (reply != null) reply.send(COPY_NOT_RUNNING, Bundle.EMPTY);
            stopSelf(startId);
            return;
        }
        new Thread(() -> {
            // One copy holds at most once; a second request while it runs answers held without another hold.
            boolean ok = copyHolding.get() || holdHq();
            if (ok && copyHolding.compareAndSet(false, true)) {
                Thread timer = new Thread(() -> {
                    try {
                        Thread.sleep(COPY_HOLD_MAX_MS);
                    } catch (InterruptedException e) {
                        // The copy finished first.
                    }
                    releaseCopyHold();
                }, "hq-copy-release");
                synchronized (LOCK) {
                    if (copyTimer != null) copyTimer.interrupt();
                    copyTimer = timer;
                }
                timer.start();
            }
            if (reply != null) reply.send(ok ? COPY_HELD : COPY_FAILED, Bundle.EMPTY);
        }, "hq-copy-hold").start();
    }

    private static void copyRelease() {
        synchronized (LOCK) {
            if (copyTimer != null) copyTimer.interrupt();
            copyTimer = null;
        }
        releaseCopyHold();
    }

    /** The copy's own hold goes once, by the screen or by the timer, never another caller's. */
    private static void releaseCopyHold() {
        if (copyHolding.compareAndSet(true, false)) releaseHq();
    }

    /** True when the running hq child was started in Active mode. */
    public static boolean childActive() {
        return childActive;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && ACTION_COPY_HOLD.equals(intent.getAction())) {
            copyHold(intent, startId);
            return START_STICKY;
        }
        if (intent != null && ACTION_COPY_RELEASE.equals(intent.getAction())) {
            copyRelease();
            return START_STICKY;
        }
        if (intent != null && example.hq.spike.download.DownloadNotices.ACTION.equals(intent.getAction())) {
            example.hq.spike.download.Downloads.INSTANCE.act(
                    intent.getStringExtra(example.hq.spike.download.DownloadNotices.EXTRA_ID),
                    intent.getStringExtra(example.hq.spike.download.DownloadNotices.EXTRA_OP));
            if (started.get()) return START_STICKY;
        }
        NotificationManager nm = getSystemService(NotificationManager.class);
        for (NotificationChannel ch : AlertPoster.channels(this)) nm.createNotificationChannel(ch);
        Notification n = notification(HubConfig.isActive(readSmall(new File(getFilesDir(), "mode"))));
        try {
            if (Build.VERSION.SDK_INT >= 34) startForeground(NOTIFICATION_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
            else startForeground(NOTIFICATION_ID, n);
        } catch (Exception e) {
            Log.e(TAG, "startForeground failed: " + e);
        }
        // The running notice moved to a Min channel under a new id; the old Low one can go only now that nothing shows on it.
        nm.deleteNotificationChannel(AlertPoster.OLD_HUB);
        if (started.compareAndSet(false, true)) {
            int gen = generation.incrementAndGet();
            example.hq.spike.voice.VoiceEngines.INSTANCE.listen(getApplicationContext());
            example.hq.spike.talk.TalkPlacing.INSTANCE.listen(getApplicationContext());
            example.hq.spike.download.Downloads.INSTANCE.start(getApplicationContext());
            new Thread(() -> supervise(gen, "hq", this::hqProcess, true), "hq-supervisor").start();
            new Thread(() -> watchNotice(gen), "hq-notice").start();
            new Thread(() -> supervise(gen, "caddy", this::caddyProcess, false), "caddy-supervisor").start();
            new Thread(() -> Alerts.watch(getApplicationContext(), () -> gen == generation.get()), "alerts").start();
            new Thread(() -> example.hq.spike.voice.VoiceHandoff.restore(getApplicationContext()), "voice-handoff").start();
            new Thread(() -> Updater.INSTANCE.watch(getApplicationContext(), () -> gen == generation.get()), "update-check").start();
            new Thread(() -> example.hq.spike.measure.TrafficWatch.watch(getApplicationContext(), () -> gen == generation.get()), "data-count").start();
            new Thread(() -> example.hq.spike.ui.settings.BackupMirror.INSTANCE.watch(getApplicationContext(), () -> gen == generation.get()), "backup-copy").start();
            new Thread(() -> example.hq.spike.WorkWake.watch(getApplicationContext(), () -> gen == generation.get()), "work-wake").start();
            new Thread(() -> example.hq.spike.bridge.DeviceFactsWatch.watch(getApplicationContext(), () -> gen == generation.get()), "device-facts").start();
            new Thread(() -> example.hq.spike.bridge.DeviceAppsWatch.watch(getApplicationContext(), () -> gen == generation.get()), "device-apps").start();
            example.hq.spike.watches.Watches.start(getApplicationContext());
            // Does nothing until the owner has turned it on (Permissions and privacy, Power cuts).
            example.hq.spike.hotspot.PowerCutHotspot.INSTANCE.start(getApplicationContext());
            new Thread(() -> example.hq.spike.hotspot.HotspotAsk.watch(getApplicationContext(), () -> gen == generation.get()), "hotspot-ask").start();
        }
        registerLockReceiver();
        // Does nothing until the owner has turned paired devices on (the pairing screen).
        BridgeSupervisor.INSTANCE.start(getApplicationContext());
        return START_STICKY;
    }

    private android.content.BroadcastReceiver lockReceiver;

    /** The screen coming on and the phone locking and unlocking reach only a receiver registered while the service runs. */
    private void registerLockReceiver() {
        if (lockReceiver != null) return;
        lockReceiver = new android.content.BroadcastReceiver() {
            @Override
            public void onReceive(Context context, Intent i) {
                String action = i.getAction();
                Context app = context.getApplicationContext();
                if (Intent.ACTION_SCREEN_OFF.equals(action)) new Thread(() -> Alerts.onLocked(app), "alerts-lock").start();
                else if (Intent.ACTION_USER_PRESENT.equals(action)) new Thread(() -> Alerts.refresh(app), "alerts-unlock").start();
                // The home screen is about to be looked at: read HQ now, while the owner is still unlocking.
                if (!Intent.ACTION_SCREEN_OFF.equals(action)) example.hq.spike.home.HqStateFeed.launcherAsked();
            }
        };
        android.content.IntentFilter filter = new android.content.IntentFilter(Intent.ACTION_SCREEN_OFF);
        filter.addAction(Intent.ACTION_SCREEN_ON);
        filter.addAction(Intent.ACTION_USER_PRESENT);
        // Exported, because the unlock comes from the system's lock screen app, which a private receiver never hears.
        // All three are broadcasts only Android may send.
        if (Build.VERSION.SDK_INT >= 33) registerReceiver(lockReceiver, filter, Context.RECEIVER_EXPORTED);
        else registerReceiver(lockReceiver, filter);
    }

    /** The hq child this process started last, or null; a proof of the server is kept for one child only (ServerProof). */
    static Process hqChild() {
        return hqProc;
    }

    /** True while hq's child process lives. */
    public static boolean hqAlive() {
        Process p = hqProc;
        return p != null && p.isAlive();
    }

    /** True while hq is being got ready to launch: it is starting, not stopped. */
    public static boolean preparing() {
        return preparing;
    }

    /** True once the service is in the foreground: the first of the four start steps. */
    public static boolean hubUp() {
        return started.get();
    }

    /** True while hq is being stopped on purpose so it starts again with a new setting. */
    public static boolean restarting() {
        return restartAsked;
    }

    private Notification notification(boolean active) {
        example.hq.spike.data.Connection status = example.hq.spike.data.HqServices.Companion.get(this).getStatus().getValue();
        example.hq.spike.ui.startup.RunningNotice.Text t = example.hq.spike.ui.startup.RunningNotice.INSTANCE.of(
                example.hq.spike.ui.shell.Words.Companion.of(this), status, active, false);
        Intent open = new Intent(this, example.hq.spike.ShellActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        if (t.getOpensSheet()) open.putExtra(example.hq.spike.ShellActivity.EXTRA_SHEET, "connection");
        android.app.PendingIntent tap = android.app.PendingIntent.getActivity(this, 0, open, android.app.PendingIntent.FLAG_IMMUTABLE | android.app.PendingIntent.FLAG_UPDATE_CURRENT);
        return new Notification.Builder(this, CHANNEL).setContentTitle(t.getTitle())
                .setContentText(t.getBody()).setContentIntent(tap).setOnlyAlertOnce(true).setLocalOnly(true).setSmallIcon(statIcon(this)).build();
    }

    private static final Bell NOTICE_WAKE = new Bell();

    /** Rung when the connection state changes, so the notice in the shade is looked at now and not at the end of its wait. */
    public static void wakeNotice() {
        NOTICE_WAKE.ring();
    }

    /** Rung when hq says something changed (a frame on the chat socket), so the alert loop looks now and not at the end of its wait. */
    public static void wakeAlerts() {
        Alerts.wake();
    }

    /** Posts the notice again when its words change (a step, a restart, a stop), never for the seconds. */
    private void watchNotice(int gen) {
        String shown = null;
        while (gen == generation.get()) {
            try {
                boolean active = HubConfig.isActive(readSmall(new File(getFilesDir(), "mode")));
                example.hq.spike.data.Connection status = example.hq.spike.data.HqServices.Companion.get(this).getStatus().getValue();
                String key = example.hq.spike.ui.startup.RunningNotice.INSTANCE.key(example.hq.spike.ui.shell.Words.Companion.of(this), status, active);
                if (!key.equals(shown)) {
                    shown = key;
                    getSystemService(NotificationManager.class).notify(NOTIFICATION_ID, notification(active));
                }
                // The words change when a start step or the link changes, which the screen shows within a second; the notice in the
                // shade can lag by seconds, and with the screen away nobody is reading it, so it looks a few times a minute then.
                NOTICE_WAKE.await(example.hq.spike.data.PollWhileShownKt.beatMs(NOTICE_LOOK_MS, NOTICE_LOOK_AWAY_MS, example.hq.spike.update.AppVisibility.INSTANCE.getVisible()));
            } catch (InterruptedException e) {
                return;
            } catch (RuntimeException e) {
                Log.w(TAG, "notice update failed: " + e);
            }
        }
    }

    private static final String PREFS = "hub";
    private static final String LAST_START = "last_start";
    private static final String LAST_EXIT = "last_exit";

    private android.content.SharedPreferences hubPrefs() {
        return getSharedPreferences(PREFS, MODE_PRIVATE);
    }

    /** When hq was last launched (epoch millis), or 0 if it never was; what the "HQ did not start" screen reports. */
    public static long lastStart(Context c) {
        return c.getSharedPreferences(PREFS, MODE_PRIVATE).getLong(LAST_START, 0);
    }

    /** The exit code of the hq run that ended last, or null while it has not ended. */
    public static Integer lastExit(Context c) {
        android.content.SharedPreferences p = c.getSharedPreferences(PREFS, MODE_PRIVATE);
        return p.contains(LAST_EXIT) ? p.getInt(LAST_EXIT, 0) : null;
    }

    /** Restarts a child with exponential backoff; a null command means "not configured", so it is skipped. */
    private void supervise(int gen, String name, Supplier<ProcessBuilder> command, boolean isHq) {
        long backoff = BACKOFF_MIN_MS;
        boolean saidUnconfigured = false;
        while (gen == generation.get()) {
            long ranMs = 0;
            Integer ended = null;
            try {
                if (isHq) preparing = true;
                ProcessBuilder pb = command.get();
                if (pb == null) {
                    if (isHq) preparing = false;
                    if (!saidUnconfigured) Log.i(TAG, name + " not configured, waiting for its files");
                    saidUnconfigured = true;
                    // hq has no command only while it is held, and a hold can end between the two looks at it.
                    if (!pause(gen, isHq ? HELD_POLL_MS : BACKOFF_MAX_MS)) return;
                    continue;
                }
                long t0 = System.currentTimeMillis();
                Process p = launch(gen, pb, isHq);
                if (isHq) preparing = false;
                if (p == null) return;
                if (isHq) handOver(p, SecretStore.lockboxKey(this));
                Log.i(TAG, name + " started");
                if (isHq) hubPrefs().edit().putLong(LAST_START, System.currentTimeMillis()).remove(LAST_EXIT).apply();
                int rc = p.waitFor();
                ended = rc;
                ranMs = System.currentTimeMillis() - t0;
                Log.w(TAG, name + " exited rc=" + rc + " after " + ranMs / 1000 + " s");
                if (isHq) hubPrefs().edit().putInt(LAST_EXIT, rc).apply();
            } catch (InterruptedException e) {
                return;
            } catch (Exception | LinkageError e) {
                Log.e(TAG, name + " failed, will retry: " + e);
            }
            if (isHq) preparing = false;
            boolean asked = isHq && restartAsked;
            if (asked) restartAsked = false;
            // Said to HQ once it answers again, so a stop nobody asked for can be explained afterwards.
            if (isHq && !asked && gen == generation.get()) example.hq.spike.data.FaultReports.INSTANCE.hqStopped(getFilesDir(), ended, ranMs);
            // An engine that keeps stopping is given up on: the next start uses the app's own hq.
            if (isHq && !asked && gen == generation.get() && example.hq.spike.engine.HqBinary.exited(this, ranMs)) {
                example.hq.spike.update.UpdateNotices.INSTANCE.engineSetAside(this);
            }
            backoff = HubConfig.nextBackoff(backoff, ranMs, asked, BACKOFF_MIN_MS, BACKOFF_MAX_MS, STABLE_RUN_MS);
            // A restart that was asked for starts again at once; only a child that stopped by itself waits.
            if (!isHq) {
                if (!pause(gen, backoff)) return;
            } else if (!asked) {
                try {
                    if (START.await(backoff)) backoff = BACKOFF_MIN_MS;
                } catch (InterruptedException e) {
                    return;
                }
            }
        }
    }

    /** Starts the child only if no stop happened since the supervisor began; the stop path takes the same lock. */
    private static Process launch(int gen, ProcessBuilder pb, boolean isHq) throws IOException {
        synchronized (LOCK) {
            if (gen != generation.get()) return null;
            Process p = pb.start();
            if (isHq) {
                hqProc = p;
                START.clear();
            } else {
                caddyProc = p;
            }
            return p;
        }
    }

    /** Gives hq the key of its Lockbox as one line and closes the pipe, so hq never waits on it. An hq that ended first says so through its exit. */
    private static void handOver(Process hq, String key) {
        try (java.io.OutputStream in = hq.getOutputStream()) {
            if (key != null) in.write((key + "\n").getBytes(StandardCharsets.US_ASCII));
        } catch (IOException e) {
            Log.w(TAG, "the Lockbox key was not handed over: " + e.getClass().getSimpleName());
        }
    }

    private static boolean pause(int gen, long ms) {
        try {
            Thread.sleep(ms);
        } catch (InterruptedException e) {
            return false;
        }
        return gen == generation.get();
    }

    /**
     * Standby runs the web app only. files/mode containing "active" runs the daemon with the relays
     * and the scheduler, which must never run at the same time as another instance on the same data.
     * Credentials come from the Keystore-backed store and are applied before the fixed settings, so
     * they cannot change the vault, config, bind address or port.
     */
    private ProcessBuilder hqProcess() {
        if (held()) return null;
        SecretStore.importPending(this, new File(getFilesDir(), "secrets.in"));
        // The app's own hq or the engine package's, chosen afresh at every start; the web pages come from the same place.
        File lib = example.hq.spike.engine.HqBinary.choose(this).getLib();
        WebAssets.sync(this, example.hq.spike.engine.HqBinary.source(this));
        boolean active = HubConfig.isActive(readSmall(new File(getFilesDir(), "mode")));
        childActive = active;
        Log.i(TAG, "hq mode: " + (active ? "active (daemon, relays)" : "standby (web only)"));
        getSystemService(NotificationManager.class).notify(NOTIFICATION_ID, notification(active));
        File home = new File(getFilesDir(), "hqhome");
        home.mkdirs();
        List<String> cmd = new ArrayList<>();
        cmd.add(lib.getPath());
        cmd.addAll(Arrays.asList(HubConfig.hqArgs(active, PORT)));
        ProcessBuilder pb = new ProcessBuilder(cmd);
        Map<String, String> fixed = new LinkedHashMap<>();
        fixed.put("HOME", home.getPath());
        fixed.put("TMPDIR", getCacheDir().getPath());
        fixed.put("HQ_PROFILE", "mobile");
        // The phone's zone, so "tomorrow" in an offer and a reminder's waking hours are the person's, not UTC.
        fixed.put("TZ", java.util.TimeZone.getDefault().getID());
        fixed.put("HQ_VAULT_PATH", new File(home, ".vault").getPath());
        fixed.put("HQ_CONFIG_PATH", new File(home, "config.yaml").getPath());
        fixed.put("HQ_WEB_STATIC_DIR", new File(getFilesDir(), "web").getPath());
        fixed.put("HQ_WEB_AUTH_TOKEN", token(this));
        fixed.put("HQ_WEB_BIND", "127.0.0.1");
        fixed.put("HQ_WS_PORT", String.valueOf(PORT));
        // Where hq listens for this app's screen service (screen/ScreenLink.kt), inside the app's own folder.
        fixed.put("HQ_PHONE_SCREEN_SOCKET", new File(home, example.hq.spike.screen.ScreenLink.SOCKET).getPath());
        // The key itself goes over standard input (`handOver`): other programs of this app can read a variable.
        fixed.put("HQ_LOCKBOX_KEY_STDIN", "1");
        Map<String, String> secrets = SecretStore.load(this);
        fixed.putAll(HubConfig.relaySwitches(secrets));
        pb.environment().putAll(HubConfig.childEnv(secrets, fixed));
        pb.redirectErrorStream(true).redirectOutput(ProcessBuilder.Redirect.appendTo(trimmed(new File(getFilesDir(), "hq.log"))));
        return pb;
    }

    private static String readSmall(File f) {
        try {
            return new String(HubConfig.readRegular(f.toPath(), MODE_FILE_MAX_BYTES), StandardCharsets.UTF_8);
        } catch (IOException e) {
            return null;
        }
    }

    /** On a debug build the owner pushes files/Caddyfile (sites, bind address, certificates); without it Caddy stays off. */
    private ProcessBuilder caddyProcess() {
        File caddyfile = new File(getFilesDir(), "Caddyfile");
        if (!caddyfile.isFile()) return null;
        File lib = new File(getApplicationInfo().nativeLibraryDir, "libcaddy.so");
        // A release APK does not carry Caddy (it could never be given a Caddyfile), so a file left from an older build starts nothing.
        if (!lib.isFile()) return null;
        File data = new File(getFilesDir(), "caddy");
        data.mkdirs();
        ProcessBuilder pb = new ProcessBuilder(lib.getPath(), "run", "--config", caddyfile.getPath(), "--adapter", "caddyfile");
        pb.directory(getFilesDir());
        Map<String, String> env = pb.environment();
        env.put("HOME", data.getPath());
        env.put("XDG_DATA_HOME", new File(data, "data").getPath());
        env.put("XDG_CONFIG_HOME", new File(data, "config").getPath());
        env.put("TMPDIR", getCacheDir().getPath());
        pb.redirectErrorStream(true).redirectOutput(ProcessBuilder.Redirect.appendTo(trimmed(new File(getFilesDir(), "caddy.log"))));
        return pb;
    }

    /**
     * Children append to their log across restarts, so start over once a log passes the cap. A log that holds a
     * sign-in link (an earlier build printed one at every start) is dropped too, so no token stays on disk in plain text.
     */
    private static File trimmed(File log) {
        if (log.length() > MAX_LOG_BYTES || holdsSignInLink(log)) log.delete();
        return log;
    }

    private static boolean holdsSignInLink(File log) {
        try {
            return new String(HubConfig.readRegular(log.toPath(), MAX_LOG_BYTES), StandardCharsets.ISO_8859_1).contains(SIGN_IN_MARK);
        } catch (IOException e) {
            return false;
        }
    }

    @Override
    public void onDestroy() {
        synchronized (LOCK) {
            generation.incrementAndGet();
            started.set(false);
            if (hqProc != null) hqProc.destroy();
            if (caddyProc != null) caddyProc.destroy();
        }
        // The loops of this run end now and not at the end of their waits.
        START.ring();
        NOTICE_WAKE.ring();
        Alerts.wake();
        BridgeSupervisor.INSTANCE.stop();
        example.hq.spike.WorkWake.release();
        example.hq.spike.WorkWake.poke();
        example.hq.spike.bridge.DeviceFactsWatch.wake();
        example.hq.spike.bridge.DeviceAppsWatch.wake();
        example.hq.spike.hotspot.HotspotAsk.wake();
        example.hq.spike.watches.Watches.stop();
        if (lockReceiver != null) {
            unregisterReceiver(lockReceiver);
            lockReceiver = null;
        }
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent i) { return null; }
}
