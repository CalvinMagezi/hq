// The popup and the kill switch. Pausing disconnects from Agent HQ and refuses every host command
// until resumed. The popup only shows what the worker reports: a state, a profile name and the
// name, time and outcome of the last command, never what a command read or touched.
const $ = (id) => globalThis.document?.getElementById(id);
const toggleEl = $("toggle");

const FAILURES = {
  paused: "paused",
  unknown_op: "not supported",
  unsupported_here: "not supported here",
  scope_not_found: "nothing matched",
  invalid_url: "address refused",
};

// The command names as a person would say them; one this list does not know keeps its own.
const COMMANDS = {
  tabs: "List tabs",
  focus: "Switch tab",
  open: "Open a tab",
  close: "Close a tab",
  look: "Read a page",
  changes: "Check for changes",
  act: "Click or type",
  act_batch: "Click or type",
  wait: "Wait for a page",
  describe: "Describe controls",
  login_form: "Find a sign-in form",
  clear_filled: "Clear filled fields",
  screenshot: "Screenshot",
  console_errors: "Read console errors",
  network_errors: "Read network errors",
};

// "just now", "3 min ago", "2 h ago"; the clock is passed in so the function stays testable.
export function ago(at, now = Date.now()) {
  const s = Math.max(0, Math.round((now - at) / 1000));
  if (s < 10) return "just now";
  if (s < 60) return `${s} s ago`;
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86400) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86400)} d ago`;
}

export function lastCommandLine(last, now = Date.now()) {
  if (!last) return "none yet";
  const outcome = last.ok ? "" : ` (${FAILURES[last.code] ?? "failed"})`;
  return `${COMMANDS[last.op] ?? last.op}${outcome}, ${ago(last.at, now)}`;
}

// The meeting notes button: there only on a Meet call, or while notes are running.
export function notesView(meet, paused) {
  const show = Boolean(meet) && !paused && (meet.here || meet.recording);
  const waiting = meet?.waiting ?? 0;
  return {
    show,
    label: meet?.recording ? "Stop taking notes" : "Take notes",
    action: meet?.recording ? "meet_stop" : "meet_start",
    line: waiting ? `${waiting} caption lines are waiting for Agent HQ.` : "",
  };
}

// Firefox only: it pairs with a code instead of being started by the browser.
function paintPair(state) {
  const form = $("pair");
  if (form) form.hidden = !state.link || state.connected || state.paused;
}

let notesAction = "meet_start";

function paintNotes(state) {
  const view = notesView(state.meet, state.paused);
  const button = $("notes");
  const line = $("notes-line");
  if (!button || !line) return;
  notesAction = view.action;
  button.hidden = !view.show;
  button.textContent = view.label;
  button.disabled = false;
  line.hidden = !view.line;
  line.textContent = view.line;
}

function paint(kind, text, detail) {
  $("dot").className = kind;
  $("status-text").textContent = text;
  $("detail").textContent = detail;
  $("mark").src = `icons/${kind}-32.png`;
}

// Each browser restarts an extension from its own place.
export function restartHint(protocol = globalThis.location?.protocol) {
  return protocol === "moz-extension:"
    ? "Turn it off and on again on the Add-ons page."
    : "Reload the extension from chrome://extensions.";
}

export function render(state) {
  if (!state) {
    paint("disconnected", "Background worker not answering", restartHint());
    // Nothing here can be pressed until the worker answers.
    toggleEl.hidden = true;
    return;
  }
  toggleEl.hidden = false;
  toggleEl.disabled = false;
  paintNotes(state);
  paintPair(state);
  const name = $("profile");
  name.disabled = false;
  // The poll below must not wipe out a name half typed.
  if (globalThis.document.activeElement !== name) name.value = state.profile_label;
  $("last").textContent = lastCommandLine(state.last_command);
  $("version").textContent = state.version ? `Extension ${state.version}` : "";
  toggleEl.classList.toggle("resume", state.paused);
  if (state.link && !state.link.paired && !state.paused) {
    paint("disconnected", "Not paired yet", "Get a code on this device and paste it below.");
    $("host").textContent = "-";
    // There is nothing to pause until it has been paired.
    toggleEl.hidden = true;
  } else if (state.paused) {
    paint("paused", "Paused", "Agent HQ cannot see or change this browser.");
    $("host").textContent = "Disconnected by you";
    toggleEl.textContent = "Resume";
  } else if (state.connected) {
    paint("connected", "Connected", "Agent HQ can read and manage tabs in this profile.");
    $("host").textContent = "Connected";
    toggleEl.textContent = "Pause and disconnect";
  } else {
    paint("disconnected", "Not connected", 'Is "hq host serve" running? It tries again by itself.');
    $("host").textContent = "Not reachable";
    toggleEl.textContent = "Pause and disconnect";
  }
}

function ask(message) {
  return chrome.runtime.sendMessage(message).catch(() => null);
}

if (typeof document !== "undefined" && toggleEl) {
  // Android opens this as a whole page, not a small box under a toolbar button.
  if (/Android/.test(globalThis.navigator?.userAgent ?? "")) document.documentElement.classList.add("android");
  toggleEl.addEventListener("click", async () => {
    toggleEl.disabled = true;
    render(await ask({ hq_popup: "toggle" }));
  });
  // Enter or clicking away saves it: it is what Agent HQ calls this profile.
  $("profile")?.addEventListener("change", async () => {
    render(await ask({ hq_popup: "rename", label: $("profile").value }));
  });
  $("pair")?.addEventListener("submit", async (event) => {
    event.preventDefault();
    const state = await ask({ hq_popup: "pair", code: $("code").value });
    const line = $("pair-line");
    line.hidden = Boolean(state?.connected);
    line.textContent = 'Not connected yet. Check the code, and that "hq host serve" is running.';
    if (state?.connected) $("code").value = "";
    render(state);
  });
  $("notes")?.addEventListener("click", async () => {
    $("notes").disabled = true;
    render(await ask({ hq_popup: notesAction }));
  });
  const refresh = async () => render(await ask({ hq_popup: "status" }));
  void refresh();
  // The popup is only open for a moment, so a light poll keeps "last command" and the connection
  // honest without the worker pushing anything.
  setInterval(refresh, 2000);
}
