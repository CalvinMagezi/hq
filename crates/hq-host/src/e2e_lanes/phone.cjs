// A lane on a real Android phone that is plugged into this computer. The tab is on the phone; the driver,
// the door and every rule stay here.
//
// Chrome's debugging socket reaches everything in the app that opens it: each tab, its cookies, its
// history. So the owner's everyday Chrome is never connected to, whatever a caller asks. The lane uses a
// browser app that is kept for tests (`TEST_BROWSERS` in `phone.rs`), which Android keeps apart from every
// other app, and in it a private context that ends with the connection.
//
// - The socket gets a name made up for this run, but any app on the phone can read the file that name is
//   handed over in, and wait under it first. So what answers has to prove which app it is before a login
//   is sent (`prove`): it opens a page only the run knows of, and Android says whose connection that is.
// - The connection goes through adb's own server and a door on loopback that opens once, for whoever
//   knows this run's word. No port of this computer leads to the phone's browser.
// - Pages go out through the lane's door on this computer (`door.cjs`), as they do on a computer. So does
//   whatever the browser does by itself, which has no password for the door and is turned away there.
// - What is changed on the phone is first written to a file on this computer (`note`), so that `phone.rs` can
//   put it back when this process was killed.
// - adb is told fixed words and names made here. No login and no page text is ever part of one.
'use strict';
const { execFile } = require('child_process');
const crypto = require('crypto');
const fs = require('fs');
const http = require('http');
const net = require('net');

const ACTIVITY = 'com.google.android.apps.chrome.Main';
// Chrome on Android gives a private context to a debugger from this version on.
const OLDEST = 154;
const FLAGS_FILE = '/data/local/tmp/chrome-command-line';
const OURS = 'hq-test-browser';
const START_WAIT = 30000;
const PROOF_WAIT = 15000;
const PACKAGE = /^[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z0-9_]+)+$/;
const EMPTY_TAB = /^(about:blank|chrome(-native)?:\/\/newtab\/?)?$/;
const NOT_IT = 'something other than the test browser answered on the phone, so nothing was sent to it. Look for an app there that you do not know';
// Chrome reads the first name, a browser without a window the second.
const NO_WAY_ROUND = ['--webrtc-ip-handling-policy=disable_non_proxied_udp', '--force-webrtc-ip-handling-policy=disable_non_proxied_udp'];

const pause = (ms) => new Promise((done) => setTimeout(done, ms));

async function openPhone({ adb, serial, app, uid, note, door, Refusal }) {
  const run = (...words) => new Promise((resolve, reject) => {
    execFile(adb, ['-s', serial, ...words], { timeout: 20000, maxBuffer: 4 << 20 }, (e, stdout) => {
      if (e) reject(new Refusal('phone_failed', 'the phone did not do that: check that it is plugged in, unlocked and has USB debugging on'));
      else resolve(String(stdout).trim());
    });
  });
  const shell = (line) => run('shell', line);

  // The file a Chrome reads its flags from is shared, so one that somebody else wrote is left alone.
  const before = await shell('cat ' + FLAGS_FILE + ' 2>/dev/null || true');
  if (before && !before.startsWith(OURS)) {
    throw new Refusal('phone_busy', 'another tool left browser flags on the phone (' + FLAGS_FILE + '). Remove that file, then ask again');
  }
  // Android gives those flags only to the app that is set as the one being debugged.
  const debugged = await shell('settings get global debug_app');
  const doorOnPhone = Number(await run('reverse', 'tcp:0', 'tcp:' + new URL(door.server).port));
  if (!(doorOnPhone > 0)) throw new Refusal('phone_failed', 'the phone could not be given its way out to the network');
  fs.writeFileSync(note + '.new', JSON.stringify({ app, debugged, door: doorOnPhone }), { mode: 0o600 });
  fs.renameSync(note + '.new', note);

  const socket = OURS + '-' + crypto.randomBytes(16).toString('hex');
  const flags = [
    OURS,
    '--remote-debugging-socket-name=' + socket,
    '--disable-fre',
    '--no-first-run',
    '--no-default-browser-check',
    '--proxy-server=http://127.0.0.1:' + doorOnPhone,
    '--proxy-bypass-list=<-loopback>',
    ...NO_WAY_ROUND,
  ].join(' ');
  const ask = (path) => get(() => dial(adbPort(), serial, socket), path);
  const stop = async () => {
    await shell('am force-stop ' + app).catch(() => {});
    await run('reverse', '--remove', 'tcp:' + doorOnPhone).catch(() => {});
  };
  try {
    try {
      await shell('am force-stop ' + app);
      await shell('settings put global debug_app ' + app);
      await shell("echo '" + flags + "' > " + FLAGS_FILE);
      await shell('am start -n ' + app + '/' + ACTIVITY + ' -a android.intent.action.VIEW -d about:blank');
      const version = await started(ask, Refusal);
      const major = Number((/\/(\d+)\./.exec(String(version.Browser)) || [])[1]);
      if (version['Android-Package'] !== app) throw new Refusal('phone_failed', NOT_IT);
      if (!(major >= OLDEST)) throw new Refusal('needs_setup', 'the test browser on the phone is too old: update it to version ' + OLDEST + ' or newer');
    } finally {
      await shell('rm -f ' + FLAGS_FILE).catch(() => {});
      await shell(PACKAGE.test(debugged) ? 'settings put global debug_app ' + debugged : 'settings delete global debug_app').catch(() => {});
    }
    await onlyEmptyTabs();
    return { endpoint: await relay(() => dial(adbPort(), serial, socket)), doorOnPhone, prove, close: stop };
  } catch (e) {
    await stop();
    throw e;
  }

  // Run before the browser is told anything that matters. Only the browser that was started can make the
  // test app open a connection to the door with the door's password, and Android's own list says which
  // app each connection to it belongs to.
  async function prove(page) {
    const guest = door.expect();
    const going = page.goto(guest.url, { timeout: PROOF_WAIT }).catch(() => {});
    try {
      if (!(await Promise.race([guest.came, pause(PROOF_WAIT)]))) throw new Refusal('phone_failed', NOT_IT);
      let ours = false;
      for (let look = 0; look < 3 && guest.waits() && !ours; look += 1) {
        const holders = connectionsTo(doorOnPhone, await shell('cat /proc/net/tcp /proc/net/tcp6 2>/dev/null || true'));
        // Long enough for a connection that ended before the list was read to be seen to have ended.
        await pause(300);
        ours = holders.length > 0 && holders.every((who) => who === uid);
      }
      if (!ours || !guest.waits()) throw new Refusal('phone_failed', NOT_IT);
    } finally { guest.leave(); }
    await going;
    // A browser that asked over https first shows its error page a moment later, which stops this once.
    await page.goto('about:blank').catch(() => page.goto('about:blank'));
    // Again, since tabs of an earlier day can take a moment to come back.
    await onlyEmptyTabs();
  }

  // The connection reaches every tab of this app, so an app that somebody browses with is left alone.
  async function onlyEmptyTabs() {
    const tabs = await ask('/json/list').catch(() => null);
    if (!Array.isArray(tabs)) throw new Refusal('phone_failed', NOT_IT);
    if (tabs.some((t) => t.type === 'page' && !EMPTY_TAB.test(String(t.url)))) {
      throw new Refusal('phone_in_use', 'the test browser on the phone has pages open, so it looks like one somebody uses. Close its tabs, and keep that app for tests only');
    }
  }
}

function adbPort() {
  const named = Number(process.env.ANDROID_ADB_SERVER_PORT);
  return named > 0 && named < 65536 ? named : 5037;
}

// The apps (by the number Android gives each) that hold a connection to `port`, from the phone's own list.
// One that its app let go of (inode 0) counts as nobody's until both sides are done with it (state 06).
function connectionsTo(port, list) {
  const wanted = ':' + port.toString(16).toUpperCase().padStart(4, '0');
  return list.split('\n').map((line) => line.trim().split(/\s+/))
    .filter((of) => of.length > 9 && of[2].endsWith(wanted) && of[3] !== '06')
    .map((of) => (of[9] === '0' ? null : Number(of[7])));
}

// A connection to a socket on the phone, through the adb server that runs on this computer.
function dial(server, serial, name) {
  return new Promise((resolve, reject) => {
    const conn = net.connect(server, '127.0.0.1');
    const fail = () => { conn.destroy(); reject(new Error('no answer')); };
    conn.setTimeout(10000, fail);
    conn.on('error', fail);
    const wanted = ['host:transport:' + serial, 'localabstract:' + name];
    const ask = () => {
      const word = wanted.shift();
      conn.write(Buffer.byteLength(word).toString(16).padStart(4, '0') + word);
    };
    let got = Buffer.alloc(0);
    const read = (chunk) => {
      got = Buffer.concat([got, chunk]);
      if (got.length < 4) return;
      if (got.subarray(0, 4).toString() !== 'OKAY') return fail();
      if (wanted.length > 0) { got = got.subarray(4); return ask(); }
      conn.off('data', read);
      conn.off('error', fail);
      conn.setTimeout(0);
      conn.pause();
      if (got.length > 4) conn.unshift(got.subarray(4));
      resolve(conn);
    };
    conn.on('data', read);
    conn.on('connect', ask);
  });
}

// One of the browser's own answers. It keeps the connection open after it, so the length says where it ends.
async function get(reach, path) {
  const conn = await reach();
  return new Promise((resolve, reject) => {
    let got = Buffer.alloc(0);
    conn.setTimeout(5000, () => conn.destroy());
    conn.on('data', (chunk) => {
      got = Buffer.concat([got, chunk]);
      const body = got.indexOf('\r\n\r\n') + 4;
      const size = Number((/^content-length: *(\d+)/im.exec(got.subarray(0, body).toString()) || [])[1]);
      if (body > 3 && got.length >= body + size) {
        try { resolve(JSON.parse(got.subarray(body, body + size).toString())); } catch (e) { reject(e); }
        conn.destroy();
      } else if (got.length > 1 << 20) conn.destroy();
    });
    conn.on('error', reject);
    conn.on('close', () => reject(new Error('no answer')));
    conn.resume();
    conn.write('GET ' + path + ' HTTP/1.1\r\nHost: localhost\r\n\r\n');
  });
}

// What the browser says it is, once it has started.
async function started(ask, Refusal) {
  const until = Date.now() + START_WAIT;
  for (;;) {
    const version = await ask('/json/version').catch(() => null);
    if (version) return version;
    if (Date.now() > until) throw new Refusal('phone_failed', 'the test browser did not start on the phone: unlock the phone, open the browser there once, then ask again');
    await pause(500);
  }
}

// The driver speaks to an address, so it gets one here, good for one connection that knows its path.
function relay(reach) {
  const path = '/' + crypto.randomBytes(24).toString('hex');
  const server = http.createServer((_, res) => { res.writeHead(404); res.end(); });
  server.on('upgrade', async (req, near, head) => {
    near.on('error', () => {});
    if (req.url !== path) return near.destroy();
    server.close();
    try {
      const far = await reach();
      far.on('error', () => near.destroy());
      near.on('close', () => far.destroy());
      far.on('close', () => near.destroy());
      const lines = ['GET /devtools/browser HTTP/1.1', 'Host: localhost', 'Connection: Upgrade', 'Upgrade: websocket'];
      for (const name of ['sec-websocket-key', 'sec-websocket-version', 'sec-websocket-extensions']) {
        if (req.headers[name]) lines.push(name + ': ' + req.headers[name]);
      }
      far.write(lines.join('\r\n') + '\r\n\r\n');
      far.write(head);
      far.pipe(near);
      near.pipe(far);
    } catch { near.destroy(); }
  });
  server.on('clientError', (_, conn) => conn.destroy());
  return new Promise((resolve, reject) => {
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      server.unref();
      resolve('ws://127.0.0.1:' + server.address().port + path);
    });
  });
}

module.exports = { openPhone, relay, NO_WAY_ROUND };
