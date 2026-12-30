// Firefox cannot start a program for an extension on Android, so this build reaches HQ through a
// WebSocket on this device (`hq chrome pair` makes the code). Loaded before background.js, which
// takes `hqLink` in place of Native Messaging. Each end proves it holds the code before anything
// moves, so an app that sits on the port first gets nothing.

// The same number as `browser_link::PORT` in the host.
const HQ_LINK_URL = "ws://127.0.0.1:47291/";
const HQ_PAIRING_KEY = "pairing_code";
const HQ_HANDSHAKE_MS = 5000;
// Firefox ends an idle background page after about 30 seconds, and the socket with it.
const HQ_AWAKE_MS = 20000;

const hqHex = (bytes) => Array.from(new Uint8Array(bytes), (b) => b.toString(16).padStart(2, "0")).join("");

async function hqProof(code, side, mine, theirs) {
  const bytes = new TextEncoder();
  const key = await crypto.subtle.importKey("raw", bytes.encode(code), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  return hqHex(await crypto.subtle.sign("HMAC", key, bytes.encode(`${side}:${mine}:${theirs}`)));
}

// What background.js expects of a native port: postMessage, disconnect, onMessage, onDisconnect.
function hqPortOn(socket) {
  const heard = [];
  const gone = [];
  let closed = false;
  let awake = setInterval(() => void chrome.runtime.getPlatformInfo().catch(() => {}), HQ_AWAKE_MS);
  const close = () => {
    if (closed) return;
    closed = true;
    clearInterval(awake);
    for (const fn of gone) fn();
  };
  socket.onclose = close;
  socket.onmessage = (event) => {
    let msg;
    try {
      msg = JSON.parse(event.data);
    } catch (_) {
      return;
    }
    for (const fn of heard) fn(msg);
  };
  return {
    postMessage(message) {
      if (socket.readyState !== WebSocket.OPEN) throw new Error("the link to HQ is closed");
      socket.send(JSON.stringify(message));
    },
    disconnect() {
      // As with a native port, the side that hangs up is not told it did.
      closed = true;
      clearInterval(awake);
      socket.close();
    },
    onMessage: { addListener: (fn) => heard.push(fn) },
    onDisconnect: { addListener: (fn) => (closed ? fn() : gone.push(fn)) },
  };
}

async function hqCode() {
  return (await chrome.storage.local.get(HQ_PAIRING_KEY))[HQ_PAIRING_KEY] ?? "";
}

async function hqOpen() {
  const code = await hqCode();
  if (!code) throw new Error("not paired with HQ yet");
  const socket = new WebSocket(HQ_LINK_URL);
  const mine = hqHex(crypto.getRandomValues(new Uint8Array(16)));
  return await new Promise((resolve, reject) => {
    const fail = (why) => {
      clearTimeout(timer);
      socket.onclose = socket.onmessage = socket.onopen = null;
      socket.close();
      reject(new Error(why));
    };
    const timer = setTimeout(() => fail("HQ did not answer"), HQ_HANDSHAKE_MS);
    let proven = false;
    socket.onclose = () => fail("the link was closed: is `hq host serve` running, and is the code right?");
    socket.onopen = () => socket.send(JSON.stringify({ type: "auth_hello", nonce: mine }));
    socket.onmessage = async (event) => {
      let msg;
      try {
        msg = JSON.parse(event.data);
      } catch (_) {
        return fail("unreadable answer");
      }
      if (!proven && msg.type === "auth_challenge" && typeof msg.nonce === "string") {
        if (msg.proof !== (await hqProof(code, "hq-server", mine, msg.nonce))) {
          return fail("whatever answered does not hold the pairing code");
        }
        proven = true;
        socket.send(JSON.stringify({ type: "auth_proof", proof: await hqProof(code, "hq-browser", mine, msg.nonce) }));
      } else if (proven && msg.type === "auth_ok") {
        clearTimeout(timer);
        resolve(hqPortOn(socket));
      } else {
        fail("unexpected answer");
      }
    };
  });
}

globalThis.hqLink = {
  open: hqOpen,
  paired: async () => Boolean(await hqCode()),
  // Takes the code as pasted, spaces and line breaks and all. Empty forgets it.
  async pair(code) {
    const clean = String(code ?? "").replace(/\s+/g, "").toLowerCase();
    if (clean && !/^[0-9a-f]{64}$/.test(clean)) return false;
    await chrome.storage.local.set({ [HQ_PAIRING_KEY]: clean });
    return true;
  },
};
