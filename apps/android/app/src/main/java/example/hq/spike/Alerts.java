package example.hq.spike;

import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.content.Context;
import android.content.SharedPreferences;
import android.util.Log;
import java.io.IOException;
import java.io.InputStream;
import example.hq.spike.measure.Counters;
import example.hq.spike.measure.DataPurpose;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.function.BooleanSupplier;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Turns HQ's unread notifications (approvals waiting on the owner, and notify_owner messages) into
 * Android notifications. HQ's web push needs a browser push service that a WebView does not have, so
 * the app asks its own hq over loopback instead. The first poll after install only records what is
 * already there, so a backlog never arrives as a flood.
 *
 * When the owner has signed the phone in to their HQ on a server (ServerHq), that HQ is asked too, with
 * the ETag of its last answer, so a list that has not changed costs a bodiless 304 on mobile data. A socket
 * to it ({@link ServerLink}) says when to ask; while the socket is down it is asked once a minute. Its items keep their own seen list and carry ServerHq.ID_PREFIX, so a notification and its
 * answer go back to the HQ that asked.
 *
 * While this device shows another device's HQ (ShownHq), that one is asked as well, on the same terms: its own seen list, and
 * ShownHq.ID_PREFIX on its ids.
 */
final class Alerts {
    private static final long POLL_MS = 20_000;
    /** The longest the loop waits when hq's live link is up and nothing needs the clock. A change on the link ends the wait at once ({@link #wake}). */
    private static final long LINKED_POLL_MS = 120_000;
    private static final int TIMEOUT_MS = 5_000;
    private static final int MAX_PER_POLL = 5;
    private static final int MAX_RESPONSE_BYTES = 1 << 20;
    private static final String PREFS = "alerts";
    private static final String SEEN = "seen";
    private static final String SERVER_SEEN = "server_seen";
    private static final String SERVER_ETAG = "server_etag";
    private static final long SERVER_POLL_MS = 60_000;
    private static final String SHOWN_SEEN = "shown_seen";
    private static final String SHOWN_ETAG = "shown_etag";
    /** Whose HQ the two above were read from. */
    private static final String SHOWN_OF = "shown_of";
    /** The look at a server HQ while its socket is up: only a backstop, the socket says when to look. */
    private static final long SERVER_LINKED_POLL_MS = 300_000;
    private static final String SEP = "\n";
    private static long lastServerPoll;
    /** One poll at a time: the loop and a reminder's alarm both ask, and two at once would post the same notice twice. */
    private static final Object POLLING = new Object();
    /** What {@link #pollNow} reports: the phone's own HQ answered, and the server HQ answered (or the phone has none). */
    static final int LOCAL_OK = 1;
    static final int SERVER_OK = 2;
    // What is on the shade with its own notice, so a lock or an unlock can post the same items again in other words.
    private static final Map<String, JSONObject> SHOWN = new LinkedHashMap<>();

    private Alerts() { }

    /** Rung when hq says something changed; the loop looks now and not at the end of its wait. */
    private static final Bell WAKE = new Bell();

    static void wake() {
        WAKE.ring();
    }

    /**
     * How long to wait before the next look. The usual 20 seconds, unless hq's chat socket is up (a change then arrives as a frame and
     * rings {@link #wake}) and nothing is waiting on the clock: no server HQ to ask, no note or task waiting to be sent, no phone mode
     * to start or end by the time of day. Then it is two minutes, which also keeps the reminder alarm renewed.
     */
    private static long nextLookMs(Context c) {
        try {
            boolean linked = example.hq.spike.data.HqServices.Companion.get(c).getConnection().getConnected().getValue();
            if (!linked) return POLL_MS;
            // Nothing on this device's own link says when the other device's HQ changed.
            if (ShownHq.target(c) != null) return POLL_MS;
            if (ServerHq.current(c) != null && !ServerLink.up()) return SERVER_POLL_MS;
            if (!example.hq.spike.capture.Outbox.Companion.of(c).all().isEmpty()) return POLL_MS;
            if (example.hq.spike.modes.ModeRunner.needsClock(c)) return POLL_MS;
            return LINKED_POLL_MS;
        } catch (RuntimeException e) {
            return POLL_MS;
        }
    }

    static void watch(Context c, BooleanSupplier alive) {
        NotificationManager nm = (NotificationManager) c.getSystemService(Context.NOTIFICATION_SERVICE);
        AlertPoster.migrate(c);
        for (NotificationChannel ch : AlertPoster.channels(c)) nm.createNotificationChannel(ch);
        nm.deleteNotificationChannel("alerts");
        ServerLink.start(c, alive);
        String lastProblem = "";
        while (alive.getAsBoolean()) {
            try {
                poll(c);
                lastProblem = "";
            } catch (IOException | JSONException | RuntimeException e) {
                String problem = e.getClass().getSimpleName();
                if (!problem.equals(lastProblem)) Log.w(HubService.TAG, "alert poll failed: " + problem);
                lastProblem = problem;
            }
            try {
                pollShown(c);
            } catch (IOException | JSONException | RuntimeException e) {
                Log.w(HubService.TAG, "shown alert poll failed: " + e.getClass().getSimpleName());
            }
            // The launcher's facts come before the slower work below, and are read even when that work fails.
            try {
                example.hq.spike.home.HqStateFeed.refresh(c);
            } catch (Exception e) {
                Log.w(HubService.TAG, "launcher refresh failed: " + e.getClass().getSimpleName());
            }
            try {
                pollServer(c);
            } catch (IOException | JSONException | RuntimeException e) {
                Log.w(HubService.TAG, "server alert poll failed: " + e.getClass().getSimpleName());
            }
            // The next reminder's alarm is kept up to date, so a reminder can wake the phone at its time (ReminderWake).
            try {
                ReminderWake.refresh(c, false);
            } catch (RuntimeException e) {
                Log.w(HubService.TAG, "reminder alarm refresh failed: " + e.getClass().getSimpleName());
            }
            // Notes and tasks saved while HQ was down go out as soon as it answers; the widgets learn what is in progress.
            try {
                example.hq.spike.capture.OutboxSender.flushNow(c);
                example.hq.spike.capture.Widgets.followedNeeds(c);
                example.hq.spike.capture.Widgets.refreshTasks(c);
                // A calendar meeting or the night hours start and end a phone mode here, with no screen open.
                example.hq.spike.modes.ModeRunner.tick(c);
            } catch (Exception e) {
                // Kotlin does not declare the IOExceptions it throws, so Java sees them only here; nothing in this step may end the poll loop.
                Log.w(HubService.TAG, "outbox flush failed: " + e.getClass().getSimpleName());
            }
            try {
                WAKE.await(Math.min(nextLookMs(c), example.hq.spike.home.HqStateFeed.dueInMs(c)));
            } catch (InterruptedException e) {
                return;
            }
        }
    }

    /**
     * Asks both HQs now, without waiting for the loop's next turn or the server's one-minute gap, for a reminder's alarm.
     * Returns which of them answered, as {@link #LOCAL_OK} and {@link #SERVER_OK}; a phone with no server counts that one as answered.
     * Blocks on the network: never call it on the main thread.
     */
    static int pollNow(Context c) {
        int answered = 0;
        try {
            poll(c);
            answered |= LOCAL_OK;
        } catch (IOException | JSONException | RuntimeException e) {
            Log.w(HubService.TAG, "alarm poll failed: " + e.getClass().getSimpleName());
        }
        try {
            synchronized (POLLING) {
                lastServerPoll = 0;
            }
            pollServer(c);
            answered |= SERVER_OK;
        } catch (IOException | JSONException | RuntimeException e) {
            Log.w(HubService.TAG, "alarm server poll failed: " + e.getClass().getSimpleName());
        }
        return answered;
    }

    /** The server HQ's socket says what waits there may have changed: look now, on the caller's thread. */
    static void serverMoved(Context c) {
        try {
            synchronized (POLLING) {
                lastServerPoll = 0;
                pollServerLocked(c);
            }
        } catch (IOException | JSONException | RuntimeException e) {
            Log.w(HubService.TAG, "server alert poll failed: " + e.getClass().getSimpleName());
        }
    }

    private static void poll(Context c) throws IOException, JSONException {
        synchronized (POLLING) {
            pollLocked(c);
        }
    }

    private static void pollLocked(Context c) throws IOException, JSONException {
        Map<String, JSONObject> items = fetch(c);
        String newest = null;
        int needing = 0;
        for (JSONObject item : items.values()) {
            if (!AlertPoster.needsYou(item) || item.optBoolean(SILENCED, false)) continue;
            if (newest == null) newest = item.optString("title", "");
            needing++;
        }
        try {
            example.hq.spike.capture.Widgets.needs(c, needing, newest);
            example.hq.spike.home.HqStateFeed.approvals(c, needing, newest, new ArrayList<>(items.values()));
        } catch (Exception e) {
            Log.w(HubService.TAG, "widget update failed: " + e.getClass().getSimpleName());
        }
        postNew(c, items, SEEN);
    }

    /** Posts what is new in [items] and takes down what is gone, against the seen list kept under [seenKey]. */
    private static void postNew(Context c, Map<String, JSONObject> all, String seenKey) {
        SharedPreferences prefs = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
        String stored = prefs.getString(seenKey, null);
        List<String> seen = stored == null || stored.isEmpty() ? new ArrayList<String>() : Arrays.asList(stored.split(SEP));
        // A silenced item gets no notice, but it is remembered as seen: turning its topic back on must not post what arrived meanwhile.
        List<String> quiet = silencedIds(all);
        // A question the owner put off is taken down and forgotten, so it is new again, with a notice, when its time comes.
        List<String> putOff = putOffIds(all);
        Map<String, JSONObject> items = new LinkedHashMap<>(all);
        items.keySet().removeAll(quiet);
        items.keySet().removeAll(putOff);
        int asking = 0;
        for (JSONObject item : items.values()) if (AlertPoster.needsYou(item)) asking++;
        AlertPoster.waitingNow(c, seenKey, asking, 1 + (ServerHq.current(c) == null ? 0 : 1) + (ShownHq.target(c) == null ? 0 : 1));
        List<String> quietNew = HubConfig.unseen(quiet, seen);
        // Inside quiet hours HQ marks what must not buzz: it stays unseen, so it is posted when the hours end.
        List<String> held = heldIds(items);
        List<String> postable = new ArrayList<>(items.keySet());
        postable.removeAll(held);
        List<String> before = new ArrayList<>(seen);
        List<String> stale = new ArrayList<>(seen);
        before.removeIf(s -> s.contains(NUDGE_MARK));
        // HQ's reminder on a question nobody answered: each new try posts the notice again, with sound.
        Map<String, JSONObject> postableItems = new LinkedHashMap<>();
        for (String id : postable) postableItems.put(id, items.get(id));
        List<String> nudges = nudgeTokens(postableItems);
        List<String> kept = new ArrayList<>(seen);
        kept.removeAll(putOff);
        kept.removeIf(s -> s.contains(NUDGE_MARK) && !nudges.contains(s));
        seen = kept;
        List<String> fresh = HubConfig.unseen(postable, seen);
        for (String token : HubConfig.unseen(nudges, seen)) {
            String id = token.substring(0, token.indexOf(NUDGE_MARK));
            if (!fresh.contains(id)) fresh.add(id);
        }
        if (stored != null) AlertPoster.cancelGone(c, before, items.keySet());
        synchronized (SHOWN) {
            for (String id : seen) if (!items.containsKey(id)) SHOWN.remove(id);
        }
        // While Needs you cannot reach the owner, questions are counted for the Inbox banner instead; when it can again, they go out once.
        boolean on = NotifAccess.INSTANCE.read(c).getNeedsOn();
        String waitKey = seenKey.equals(SEEN) ? NotifAccess.WAITING : seenKey.equals(SHOWN_SEEN) ? NotifAccess.SHOWN_WAITING : NotifAccess.SERVER_WAITING;
        List<String> waiting = NotifAccess.INSTANCE.ids(prefs.getString(waitKey, ""));
        waiting.retainAll(items.keySet());
        if (stored != null && !on) {
            for (String id : fresh) if (AlertPoster.needsYou(items.get(id)) && !waiting.contains(id)) waiting.add(id);
        }
        List<String> replay = new ArrayList<>();
        if (on) {
            for (String id : items.keySet()) if (waiting.contains(id) && AlertPoster.needsYou(items.get(id))) replay.add(id);
            waiting.clear();
        }
        prefs.edit().putString(waitKey, String.join(SEP, waiting)).apply();
        if (stored != null && on && !replay.isEmpty()) {
            Map<String, JSONObject> back = new LinkedHashMap<>();
            for (String id : AlertPoster.post(c, items, replay, MAX_PER_POLL, true)) back.put(id, items.get(id));
            track(back);
        }
        // Forgetting a put-off question or a reminder that ended is saved even when nothing is new: its next time must count as new.
        boolean forgot = seen.size() != stale.size();
        if (fresh.isEmpty() && quietNew.isEmpty() && stored != null && !forgot) return;
        if (stored != null && on && !fresh.isEmpty()) {
            List<String> shown = AlertPoster.post(c, items, fresh, MAX_PER_POLL);
            Map<String, JSONObject> mine = new LinkedHashMap<>();
            for (String id : shown) mine.put(id, items.get(id));
            track(mine);
        }
        List<String> learned = new ArrayList<>(fresh);
        learned.addAll(quietNew);
        learned.addAll(nudges);
        String joined = String.join(SEP, HubConfig.remember(seen, learned, HubConfig.SEEN_CAP));
        prefs.edit().putString(seenKey, joined).apply();
    }

    static final String SILENCED = "silenced";

    /**
     * Whether HQ says this item may buzz the phone (its `alert` field, which an older HQ omits). A helper's request that its fleet
     * answers, a dismiss-only notice and a tip stay in the Inbox with no notice, the same rule web push follows.
     */
    static boolean mayAlert(JSONObject item) {
        return item.optBoolean("alert", true);
    }

    /** The ids in [items] whose topic the owner silenced, or that HQ says may not alert. */
    static List<String> silencedIds(Map<String, JSONObject> items) {
        List<String> out = new ArrayList<>();
        for (Map.Entry<String, JSONObject> e : items.entrySet()) if (e.getValue().optBoolean(SILENCED, false) || !mayAlert(e.getValue())) out.add(e.getKey());
        return out;
    }

    /** The ids of open questions the owner put off until later (HQ's `metadata.ask.status` is `snoozed`). */
    static List<String> putOffIds(Map<String, JSONObject> items) {
        List<String> out = new ArrayList<>();
        for (Map.Entry<String, JSONObject> e : items.entrySet()) {
            JSONObject meta = e.getValue().optJSONObject("metadata");
            JSONObject ask = meta == null ? null : meta.optJSONObject("ask");
            if (ask != null && "snoozed".equals(ask.optString("status", ""))) out.add(e.getKey());
        }
        return out;
    }

    /** What a seen-list entry for a reminder carries after the item's id: `id#nudge2`, `id#nudge3`. */
    static final String NUDGE_MARK = "#nudge";

    /** One entry per waiting question HQ has reminded (`metadata.ask.nudge.try` of 2 or 3), so each new try is told apart from the last. */
    static List<String> nudgeTokens(Map<String, JSONObject> items) {
        List<String> out = new ArrayList<>();
        for (Map.Entry<String, JSONObject> e : items.entrySet()) {
            JSONObject meta = e.getValue().optJSONObject("metadata");
            JSONObject ask = meta == null ? null : meta.optJSONObject("ask");
            JSONObject nudge = ask == null ? null : ask.optJSONObject("nudge");
            int attempt = nudge == null ? 0 : nudge.optInt("try", 0);
            if (attempt >= 2 && !"snoozed".equals(ask.optString("status", ""))) out.add(e.getKey() + NUDGE_MARK + attempt);
        }
        return out;
    }

    /** The ids HQ says not to buzz for now (`held`: the owner's quiet hours are in force). An older HQ never sends it. */
    static List<String> heldIds(Map<String, JSONObject> items) {
        List<String> out = new ArrayList<>();
        for (Map.Entry<String, JSONObject> e : items.entrySet()) if (e.getValue().optBoolean("held", false)) out.add(e.getKey());
        return out;
    }

    /** Remembers items that now have their own notice, so a lock, an unlock or the details switch can post them again. */
    static void track(Map<String, JSONObject> shown) {
        synchronized (SHOWN) {
            SHOWN.putAll(shown);
        }
    }

    /** The phone is locking: every detailed notice is posted again in general words, without sound. */
    static void onLocked(Context c) {
        repost(c, true);
    }

    /** The phone is unlocked, or the details switch changed: notices are posted again in the words that now apply, without sound. */
    static void refresh(Context c) {
        repost(c, false);
    }

    private static void repost(Context c, boolean forceGeneral) {
        Map<String, JSONObject> copy;
        synchronized (SHOWN) {
            copy = new LinkedHashMap<>(SHOWN);
        }
        try {
            AlertPoster.repost(c, copy, forceGeneral);
        } catch (RuntimeException e) {
            Log.w(HubService.TAG, "re-post failed: " + e.getClass().getSimpleName());
        }
    }

    /**
     * Starts the server's lists over: on sign-in with an empty seen list, so the questions already waiting
     * there (at most MAX_PER_POLL of them) are shown at once, and on Disconnect with none.
     */
    static void resetServer(Context c, boolean signedIn) {
        SharedPreferences.Editor edit = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().remove(SERVER_ETAG);
        AlertPoster.forgetWaiting(SERVER_SEEN);
        // Signed in again: the notice that said this phone was signed out is no longer true.
        if (signedIn) c.getSystemService(NotificationManager.class).cancel(NoticeIds.SERVER_SIGNED_OUT);
        if (signedIn) edit.putString(SERVER_SEEN, "");
        else edit.remove(SERVER_SEEN);
        edit.apply();
        lastServerPoll = 0;
    }

    /** The owner's HQ on a server, at most once a minute (five with its socket up); nothing when the phone is not signed in to one. */
    private static void pollServer(Context c) throws IOException, JSONException {
        synchronized (POLLING) {
            pollServerLocked(c);
        }
    }

    private static void pollServerLocked(Context c) throws IOException, JSONException {
        long now = android.os.SystemClock.elapsedRealtime();
        long gap = ServerLink.up() ? SERVER_LINKED_POLL_MS : SERVER_POLL_MS;
        if (lastServerPoll != 0 && now - lastServerPoll < gap) return;
        lastServerPoll = now;
        ServerHq.Server server = ServerHq.current(c);
        if (server == null) return;
        SharedPreferences prefs = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
        ServerHq.Reply reply = ServerHq.call(server.getAddress(), "/api/notifications?state=pending&limit=30", server.getToken(), null, prefs.getString(SERVER_ETAG, null));
        Counters.get(c).addBytes(DataPurpose.ServerChecks, Counters.metered(c), reply.body.length());
        if (reply.status == 304) return;
        if (reply.status == 401) {
            ServerHq.markSignedOut(c);
            prefs.edit().remove(SERVER_ETAG).remove(SERVER_SEEN).apply();
            AlertPoster.forgetWaiting(SERVER_SEEN);
            AlertPoster.serverSignedOut(c);
            return;
        }
        if (reply.status != 200) throw new IOException("server status " + reply.status);
        postNew(c, itemsOf(reply.body, ServerHq.ID_PREFIX), SERVER_SEEN);
        // Kept only once its list was handled, so a failed pass asks for the whole list again.
        prefs.edit().putString(SERVER_ETAG, reply.etag).apply();
    }

    /**
     * The HQ of the device this one shows, asked with the ETag of its last answer. While the link to it is down its notices stay as
     * they are; once this device stops showing it, or shows another, they are taken down.
     */
    static void pollShown(Context c) throws IOException, JSONException {
        synchronized (POLLING) {
            SharedPreferences prefs = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
            String shown = ShownHq.target(c);
            if (!java.util.Objects.equals(shown, prefs.getString(SHOWN_OF, null))) forgetShown(c, shown);
            if (shown == null) return;
            ShownHq.Link link = ShownHq.link();
            if (link == null || !ServerProof.ensure(link.getBase(), link.getToken())) return;
            HttpURLConnection h = Loopback.open(new URL(link.getBase() + "/api/notifications?state=pending&limit=30"));
            h.setConnectTimeout(TIMEOUT_MS);
            h.setReadTimeout(TIMEOUT_MS);
            h.setInstanceFollowRedirects(false);
            h.setRequestProperty("Authorization", "Bearer " + link.getToken());
            String etag = prefs.getString(SHOWN_ETAG, null);
            if (etag != null) h.setRequestProperty("If-None-Match", etag);
            int status = h.getResponseCode();
            if (status == 304) return;
            if (status != 200) throw new IOException("status " + status);
            postNew(c, itemsOf(read(h.getInputStream()), ShownHq.ID_PREFIX), SHOWN_SEEN);
            // Kept only once its list was handled, so a failed pass asks for the whole list again.
            prefs.edit().putString(SHOWN_ETAG, h.getHeaderField("ETag")).apply();
        }
    }

    /** Takes down the notices of the HQ that was shown and starts the lists over for [now]. */
    private static void forgetShown(Context c, String now) {
        SharedPreferences prefs = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
        List<String> seen = NotifAccess.INSTANCE.ids(prefs.getString(SHOWN_SEEN, ""));
        AlertPoster.cancelGone(c, seen, new java.util.HashSet<>());
        synchronized (SHOWN) {
            SHOWN.keySet().removeIf(ShownHq::isShown);
        }
        AlertPoster.forgetWaiting(SHOWN_SEEN);
        prefs.edit().remove(SHOWN_SEEN).remove(SHOWN_ETAG).remove(NotifAccess.SHOWN_WAITING).putString(SHOWN_OF, now).apply();
    }

    /** Unread items, newest first, keyed by id. */
    private static Map<String, JSONObject> fetch(Context c) throws IOException, JSONException {
        String token = HubService.token(c);
        // Nothing goes out with the token until hq runs and has proved it holds the port (ServerProof): before that, at boot or
        // while it restarts, another app could be answering on it.
        if (!HubService.hqAlive() || !ServerProof.ensure(ServerProof.localBase(), token)) throw new IOException("hq is not up yet");
        HttpURLConnection h = Loopback.open(new URL(ServerProof.localBase() + "/api/notifications?state=pending&limit=30"));
        h.setConnectTimeout(TIMEOUT_MS);
        h.setReadTimeout(TIMEOUT_MS);
        h.setRequestProperty("Authorization", "Bearer " + token);
        int status;
        try {
            status = h.getResponseCode();
        } catch (IOException e) {
            ServerProof.forget();
            throw e;
        }
        if (status == 401) HubService.recoverToken(c);
        if (status != 200) throw new IOException("status " + status);
        String body = read(h.getInputStream());
        // Kept for the app to show at once when this notice is tapped, before its own first read is back.
        example.hq.spike.data.InboxCache.save(c, body);
        return itemsOf(body, "");
    }

    /** The items of a notifications reply, newest first, keyed by id with [prefix] put in front of it. */
    private static Map<String, JSONObject> itemsOf(String body, String prefix) throws JSONException {
        JSONArray arr = new JSONObject(body).getJSONArray("notifications");
        Map<String, JSONObject> out = new LinkedHashMap<>();
        for (int i = 0; i < arr.length(); i++) {
            JSONObject o = arr.getJSONObject(i);
            String id = prefix + o.getString("id");
            o.put("id", id);
            out.put(id, o);
        }
        return out;
    }

    private static String read(InputStream in) throws IOException {
        try (InputStream s = in) {
            byte[] buf = new byte[MAX_RESPONSE_BYTES];
            int n = 0;
            for (int r; n < buf.length && (r = s.read(buf, n, buf.length - n)) > 0; ) n += r;
            return new String(buf, 0, n, StandardCharsets.UTF_8);
        }
    }
}
