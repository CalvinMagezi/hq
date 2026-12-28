// Reads Google Meet's live captions, only after the owner presses "Take notes" in the popup, and
// hands the lines to the worker. A badge on the page says so for as long as it runs. It reads the
// text Meet draws and presses one thing, the captions button. It records no audio and no video.
(() => {
  if (globalThis.__hqMeet) return;

  const REGION = '[role="region"][aria-label="Captions"]';
  const LEAVE = 'button[aria-label*="Leave call" i]';
  const READ_MS = 1_000;
  const SEND_MS = 3_000;
  const HEARTBEAT_MS = 60_000;
  const NO_CAPTIONS_MS = 20_000;
  const LEFT_MS = 10_000;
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
    const box = document.createElement("div");
    box.setAttribute("data-hq-meet", "");
    box.style.cssText =
      "position:fixed;top:12px;left:12px;z-index:2147483647;display:flex;align-items:center;" +
      "gap:10px;padding:8px 12px;border-radius:8px;background:#15151a;color:#f2f2f5;" +
      "font:13px/1.4 system-ui,sans-serif;box-shadow:0 2px 10px rgba(0,0,0,.4)";
    const text = document.createElement("span");
    const stop = document.createElement("button");
    stop.type = "button";
    stop.textContent = "Stop";
    stop.style.cssText =
      "border:1px solid #62626c;border-radius:6px;background:transparent;color:inherit;" +
      "font:inherit;cursor:pointer;padding:2px 10px";
    stop.addEventListener("click", () => void finish());
    box.append(text, stop);
    document.documentElement.append(box);
    return { box, text, stop };
  }

  function turnCaptionsOn() {
    const button = [...document.querySelectorAll("button[aria-label]")].find((b) =>
      /turn on captions/i.test(b.getAttribute("aria-label")),
    );
    button?.click();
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
    const reply = await chrome.runtime
      .sendMessage({
        hq_meet: "lines",
        session: current.session,
        meeting: current.meeting,
        lines,
        ended,
      })
      .catch(() => null);
    if (reply?.ok) {
      for (const line of lines) {
        if (current.unsent.get(line.id) === line) current.unsent.delete(line.id);
      }
    }
  }

  function tick() {
    if (!run) return;
    read();
    const now = Date.now();
    if (document.querySelector(LEAVE)) {
      run.inCall = now;
    } else if (run.inCall && now - run.inCall > LEFT_MS) {
      void finish();
      return;
    }
    const seen = run.ids.size;
    if (!seen && now - run.startedAt > NO_CAPTIONS_MS) {
      run.badge.text.textContent = "Agent HQ sees no captions yet. Turn them on: press c.";
      turnCaptionsOn();
    } else {
      run.badge.text.textContent = seen
        ? `Agent HQ is taking notes (${seen} ${seen === 1 ? "line" : "lines"})`
        : "Agent HQ is taking notes";
    }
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
      sentAt: 0,
      badge: badge(),
      observer: new MutationObserver(() => run && read()),
    };
    if (!document.querySelector(REGION)) turnCaptionsOn();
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

  globalThis.__hqMeet = { readBlocks, mergeText, createTranscript, closingWords };

  globalThis.chrome?.runtime?.onMessage?.addListener((msg, sender, reply) => {
    if (sender.id !== chrome.runtime.id || !msg?.hq_meet) return false;
    if (msg.hq_meet === "start") {
      reply({ ok: true, session: start(msg.session) });
    } else if (msg.hq_meet === "stop") {
      void finish().then(() => reply({ ok: true }));
      return true;
    }
    return false;
  });

  globalThis.addEventListener?.("pagehide", () => void finish());
})();
