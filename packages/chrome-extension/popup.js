// The kill switch. Pausing disconnects from Agent HQ and refuses every host command until resumed.
const statusEl = document.getElementById("status");
const detailEl = document.getElementById("detail");
const toggleEl = document.getElementById("toggle");

function render(state) {
  if (!state) {
    statusEl.textContent = "Background worker not answering";
    detailEl.textContent = "Reload the extension from chrome://extensions.";
    toggleEl.disabled = true;
    return;
  }
  toggleEl.disabled = false;
  if (state.paused) {
    statusEl.textContent = "Paused";
    detailEl.textContent = "Agent HQ cannot see or change this browser.";
    toggleEl.textContent = "Resume";
  } else {
    statusEl.textContent = state.connected ? "Connected to Agent HQ" : "Not connected";
    detailEl.textContent = state.connected
      ? `Profile: ${state.profile_label}`
      : "Is `hq host serve` running? It retries by itself.";
    toggleEl.textContent = "Pause and disconnect";
  }
}

function ask(message) {
  return chrome.runtime.sendMessage(message).catch(() => null);
}

toggleEl.addEventListener("click", async () => {
  toggleEl.disabled = true;
  render(await ask({ hq_popup: "toggle" }));
});

ask({ hq_popup: "status" }).then(render);
