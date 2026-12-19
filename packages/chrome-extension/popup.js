// The popup and the kill switch. Pausing disconnects from Agent HQ and refuses every host command
// until resumed. The popup only shows what the worker reports: a state, a profile name and the
// name, time and outcome of the last command, never what a command read or touched.
const $ = (id) => globalThis.document?.getElementById(id);
const toggleEl = $("toggle");

const FAILURES = {
  paused: "paused",
  unknown_op: "not supported",
  scope_not_found: "nothing matched",
  invalid_url: "address refused",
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
  return `${last.op}${outcome}, ${ago(last.at, now)}`;
}

function paint(kind, text, detail) {
  $("dot").className = kind;
  $("status-text").textContent = text;
  $("detail").textContent = detail;
  $("mark").src = `icons/${kind}-32.png`;
}

export function render(state) {
  if (!state) {
    paint("disconnected", "Background worker not answering",
      "Reload the extension from chrome://extensions.");
    toggleEl.disabled = true;
    return;
  }
  toggleEl.disabled = false;
  $("profile").textContent = state.profile_label;
  $("last").textContent = lastCommandLine(state.last_command);
  $("version").textContent = state.version ? `Extension ${state.version}` : "";
  toggleEl.classList.toggle("resume", state.paused);
  if (state.paused) {
    paint("paused", "Paused", "Agent HQ cannot see or change this browser.");
    $("host").textContent = "Disconnected by you";
    toggleEl.textContent = "Resume";
  } else if (state.connected) {
    paint("connected", "Connected", "Agent HQ can read and manage tabs in this profile.");
    $("host").textContent = "Connected";
    toggleEl.textContent = "Pause and disconnect";
  } else {
    paint("disconnected", "Not connected", "Is `hq host serve` running? It retries by itself.");
    $("host").textContent = "Not reachable";
    toggleEl.textContent = "Pause and disconnect";
  }
}

function ask(message) {
  return chrome.runtime.sendMessage(message).catch(() => null);
}

if (typeof document !== "undefined" && toggleEl) {
  toggleEl.addEventListener("click", async () => {
    toggleEl.disabled = true;
    render(await ask({ hq_popup: "toggle" }));
  });
  const refresh = async () => render(await ask({ hq_popup: "status" }));
  void refresh();
  // The popup is only open for a moment, so a light poll keeps "last command" and the connection
  // honest without the worker pushing anything.
  setInterval(refresh, 2000);
}
