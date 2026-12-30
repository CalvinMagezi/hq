// Reads Google Meet's live captions, only after the owner presses "Take notes" in the popup, and
// hands the lines to the worker. A badge on the page says so for as long as it runs, and says when
// nothing is being noted or saved. It reads the text Meet draws and presses one thing, the captions
// button. It records no audio and no video.
(() => {
  // A reader left behind by a reload of the extension can no longer reach it: the new one takes over.
  if (globalThis.__hqMeet?.alive()) return;
  const runtime = globalThis.chrome?.runtime;

  const REGION = '[role="region"][aria-label="Captions"]';
  const LEAVE = 'button[aria-label*="Leave call" i]';
  const READ_MS = 1_000;
  const SEND_MS = 3_000;
  const HEARTBEAT_MS = 60_000;
  /** A call that drops shows no "Leave" button while Meet reconnects, so leaving is not rushed. */
  const LEFT_MS = 60_000;
  /** After the owner presses "Leave call" themselves there is nothing to wait for. */
  const CLICKED_LEFT_MS = 3_000;
  /** Notes started before joining, and never joined, end by themselves. */
  const LOBBY_MS = 20 * 60_000;
  const UNSAVED_MS = 20_000;
  const PRESS_EVERY_MS = 5_000;
  /** A shared run shorter than this is chance, not the same sentence with its start cut off. */
  const MIN_OVERLAP = 20;
  /** A line this long that comes back word for word is Meet drawing it again, not someone repeating it. */
  const REDRAWN_CHARS = 25;
  const REDRAWN_AMONG = 40;
  const CLOSING_MS = 15_000;

  /**
   * The caption blocks in Meet's captions region: an avatar, a name and what was said. Read by
   * shape, not by class name, since Meet's class names change without notice.
   */
  function readBlocks(region, depth = 0) {
    const out = [];
    for (const el of region?.children ?? []) {
      if (!el.querySelector("img")) continue;
      const said = [...el.children].findLast(
        (k) => k.tagName === "DIV" && !k.querySelector("img") && k.textContent.trim(),
      );
      const name = el.querySelector("span");
      if (said && name && !said.contains(name)) {
        out.push({ el, who: name.textContent.trim(), text: said.textContent.trim() });
      } else if (depth < 3) {
        out.push(...readBlocks(el, depth + 1));
      }
    }
    return out;
  }

  /** `now` is a later reading of the block that read `before`. Meet drops the start of a long one. */
  function mergeText(before, now) {
    if (before.endsWith(now)) return before;
    if (now.startsWith(before)) return now;
    for (let k = Math.min(before.length, now.length) - 1; k >= MIN_OVERLAP; k--) {
      if (before.endsWith(now.slice(0, k))) return before + now.slice(k);
    }
    return now;
  }

  /** One line per turn of speech. A line keeps its id while Meet goes on rewriting it. */
  function createTranscript(firstId) {
    let next = firstId;
    const lines = new WeakMap();
    const recent = [];
    return {
      /** The lines that are new or have changed. */
      take(blocks, at) {
        const changed = [];
        for (const { el, who, text } of blocks) {
          if (!text) continue;
          const line = lines.get(el);
          if (!line || line.who !== who) {
            // Meet rebuilds its blocks when the layout changes, which would file them twice.
            const redrawn =
              text.length >= REDRAWN_CHARS && recent.find((l) => l.who === who && l.text === text);
            if (redrawn) {
              lines.set(el, redrawn);
              continue;
            }
            const fresh = { id: next++, who, text, at };
            lines.set(el, fresh);
            recent.push(fresh);
            if (recent.length > REDRAWN_AMONG) recent.shift();
            changed.push({ ...fresh });
            continue;
          }
          const merged = mergeText(line.text, text);
          if (merged !== line.text) {
            line.text = merged;
            changed.push({ ...line });
          }
        }
        return changed;
      },
    };
  }

  let run = null;

  const meetingNow = () => ({
    code: location.pathname.split("/").filter(Boolean)[0] ?? "",
    title: document.title.replace(/^Meet\s*[–—:-]\s*/, "").trim(),
  });

  function badge() {
    for (const old of document.querySelectorAll("[data-hq-meet]")) old.remove();
    const box = document.createElement("div");
    box.setAttribute("data-hq-meet", "");
    box.style.cssText =
      "position:fixed;top:12px;left:12px;z-index:2147483647;display:flex;align-items:center;" +
      "box-sizing:border-box;max-width:calc(100vw - 24px);" +
      "gap:10px;padding:8px 12px;border-radius:8px;background:#15151a;color:#f2f2f5;" +
      "font:13px/1.4 system-ui,sans-serif;box-shadow:0 2px 10px rgba(0,0,0,.4)";
    const text = document.createElement("span");
    const stop = document.createElement("button");
    stop.type = "button";
    stop.textContent = "Stop";
    stop.style.cssText =
      "border:1px solid #62626c;border-radius:6px;background:transparent;color:inherit;" +
      "font:inherit;cursor:pointer;padding:2px 10px;flex:none;white-space:nowrap";
    // The card is styled on the element alone, so hover is set here too.
    stop.addEventListener("pointerenter", () => (stop.style.background = "#2e2e36"));
    stop.addEventListener("pointerleave", () => (stop.style.background = "transparent"));
    stop.addEventListener("click", () => void finish());
    box.append(text, stop);
    document.documentElement.append(box);
    return { box, text, stop };
  }

  /** Meet's own captions button, by what it offers to do. */
  const captionsButton = (offer) =>
    [...document.querySelectorAll("button[aria-label]")].find((b) =>
      offer.test(b.getAttribute("aria-label")),
    );

  /** Meet's button is believed first; without one, whether the captions region is there. */
  function captionsOn() {
    if (captionsButton(/turn off captions/i)) return true;
    if (captionsButton(/turn on captions/i)) return false;
    return Boolean(document.querySelector(REGION));
  }

  /** What the badge says, and whether it is something the owner has to act on. */
  function badgeState({ count, inCall, captions, unsaved }) {
    if (unsaved) {
      return { warn: true, text: "Agent HQ is not saving these notes. Reload this page to go on." };
    }
    if (!inCall) {
      return { warn: false, text: "Agent HQ takes notes while you are in the call." };
    }
    if (!captions) {
      return {
        warn: true,
        text: `Captions are off, so ${count ? "nothing new" : "nothing"} is being noted. Turn them on: press c.`,
      };
    }
    if (!count) {
      return { warn: false, text: "Captions are on. Agent HQ has heard nothing yet." };
    }
    return {
      warn: false,
      text: `Agent HQ is taking notes (${count} ${count === 1 ? "line" : "lines"})`,
    };
  }

  function read() {
    const region = document.querySelector(REGION);
    if (region && run.region !== region) {
      run.observer.disconnect();
      run.observer.observe(region, { childList: true, subtree: true, characterData: true });
      run.region = region;
    }
    for (const line of run.transcript.take(readBlocks(region), Date.now())) {
      run.unsent.set(line.id, line);
      run.ids.add(line.id);
    }
  }

  async function send(ended = false) {
    const current = run;
    if (!current) return;
    const lines = [...current.unsent.values()];
    if (!ended && !lines.length && Date.now() - current.sentAt < HEARTBEAT_MS) return;
    current.sentAt = Date.now();
    let reply = null;
    try {
      // Throws at once, not only rejects, once the extension has been reloaded under this page.
      reply = await chrome.runtime.sendMessage({
        hq_meet: "lines",
        session: current.session,
        meeting: current.meeting,
        lines,
        ended,
      });
    } catch {
      reply = null;
    }
    if (reply?.ok) {
      current.failedAt = 0;
      for (const line of lines) {
        if (current.unsent.get(line.id) === line) current.unsent.delete(line.id);
      }
    } else {
      current.failedAt ||= Date.now();
    }
  }

  function tick() {
    if (!run) return;
    read();
    const now = Date.now();
    const inCall = Boolean(document.querySelector(LEAVE));
    if (inCall) {
      run.inCall = now;
      if (run.clickedLeave && now - run.clickedLeave > CLICKED_LEFT_MS) run.clickedLeave = 0;
    } else if (
      run.inCall
        ? now - run.inCall > (run.clickedLeave ? CLICKED_LEFT_MS : LEFT_MS)
        : now - run.startedAt > LOBBY_MS
    ) {
      void finish();
      return;
    }
    const captions = captionsOn();
    if (!inCall) {
      // Meet may bring a rejoined call back with captions off.
      run.hadCaptions = false;
    } else if (captions) {
      run.hadCaptions = true;
    } else if (!run.hadCaptions && now - run.pressedAt > PRESS_EVERY_MS) {
      // Turned on for the owner as they join. Captions they turn off later stay off.
      run.pressedAt = now;
      captionsButton(/turn on captions/i)?.click();
    }
    const state = badgeState({
      count: run.ids.size,
      inCall,
      captions,
      unsaved: run.failedAt > 0 && now - run.failedAt > UNSAVED_MS,
    });
    run.badge.text.textContent = state.text;
    run.badge.box.style.background = state.warn ? "#7a3b00" : "#15151a";
  }

  function start(session) {
    if (run) return run.session;
    const startedAt = Date.now();
    run = {
      session,
      startedAt,
      meeting: { ...meetingNow(), started_at: startedAt },
      transcript: createTranscript(startedAt),
      unsent: new Map(),
      ids: new Set(),
      region: null,
      inCall: 0,
      clickedLeave: 0,
      hadCaptions: false,
      pressedAt: 0,
      sentAt: 0,
      failedAt: 0,
      badge: badge(),
      observer: new MutationObserver(() => run && read()),
    };
    run.timers = [setInterval(tick, READ_MS), setInterval(() => void send(), SEND_MS)];
    tick();
    void send();
    return session;
  }

  /** What happens to the notes now, for someone who has just closed the call. */
  function closingWords(count) {
    if (!count) return "Agent HQ saw no captions in this call, so there is nothing to file.";
    return (
      `Agent HQ kept ${count} ${count === 1 ? "line" : "lines"}. It files the transcript and ` +
      "minutes under Meetings when it next reaches this computer, usually within 5 minutes, " +
      "and tells you when they are ready."
    );
  }

  async function finish() {
    if (!run) return;
    read();
    run.timers.forEach(clearInterval);
    run.observer.disconnect();
    const { box, text, stop } = run.badge;
    text.textContent = closingWords(run.ids.size);
    stop.textContent = "Close";
    stop.onclick = () => box.remove();
    setTimeout(() => box.remove(), CLOSING_MS);
    const last = send(true);
    run = null;
    await last;
  }

  globalThis.__hqMeet = {
    alive: () => Boolean(runtime?.id),
    readBlocks,
    mergeText,
    createTranscript,
    closingWords,
    badgeState,
  };

  runtime?.onMessage?.addListener((msg, sender, reply) => {
    if (sender.id !== runtime.id || !msg?.hq_meet) return false;
    if (msg.hq_meet === "start") {
      reply({ ok: true, session: start(msg.session) });
    } else if (msg.hq_meet === "stop") {
      void finish().then(() => reply({ ok: true }));
      return true;
    }
    return false;
  });

  globalThis.document?.addEventListener?.(
    "click",
    (event) => {
      if (run && event.target?.closest?.(LEAVE)) run.clickedLeave = Date.now();
    },
    true,
  );

  // A reload or a way out of the page is not the end of the meeting: the worker decides that. Only
  // what was said is handed over.
  globalThis.addEventListener?.("pagehide", () => {
    if (!run) return;
    read();
    run.sentAt = 0;
    void send();
  });

  // Notes that were running in this tab go on after the page is loaded again.
  if (runtime?.id) {
    void Promise.resolve(runtime.sendMessage({ hq_meet: "loaded", code: meetingNow().code }))
      .then((reply) => reply?.session && start(reply.session))
      .catch(() => {});
  }
})();
