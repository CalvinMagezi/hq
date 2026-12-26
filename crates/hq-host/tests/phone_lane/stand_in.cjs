// The Chromium worker on a phone that is not there: this file is `adb`, adb's server, the phone's browser
// (Chromium on this computer, started with the flags the worker left and asked over the same socket
// protocol) and a small site with a sign-in. It prints one JSON object with what came of each run.
//
// Usage: node stand_in.cjs <folder of the worker> <folder for state>
'use strict';
const { spawn } = require('child_process');
const dgram = require('dgram');
const fs = require('fs');
const http = require('http');
const net = require('net');
const os = require('os');
const path = require('path');
const { chromium } = require('playwright');

const [worker, state] = process.argv.slice(2);
const at = (name) => path.join(state, name);
const read = (name) => (fs.existsSync(at(name)) ? fs.readFileSync(at(name), 'utf8') : null);
const APP = 'com.chrome.dev';
const UID = process.getuid();

// `adb`, as the worker and the host run it. What is on the phone is files in the state folder: `flags`,
// `debugged`, `browser` (the one that runs), `tab` (what its own profile has open) and `cut` (the worker
// dies while the browser starts).
const ADB = `#!/usr/bin/env node
const { spawn } = require('child_process');
const fs = require('fs');
const at = (name) => ${JSON.stringify(state + '/')} + name;
const read = (name, none) => (fs.existsSync(at(name)) ? fs.readFileSync(at(name), 'utf8') : none);
const words = process.argv.slice(2);
fs.appendFileSync(at('calls'), JSON.stringify(words) + '\\n');
if (words[0] === 'devices') { console.log('PHONE1 device model:Pixel_9'); process.exit(0); }
const [verb, line] = words.slice(2);
if (verb === 'reverse') { if (line !== '--remove') console.log(words[4].slice(4)); process.exit(0); }
const file = /'(.*)' > /.exec(line);
if (line.startsWith('pm list')) console.log('package:com.android.chrome uid:1\\npackage:${APP} uid:${UID}');
else if (line === 'dumpsys power') console.log('mWakefulness=Awake');
else if (line.startsWith('dumpsys window')) console.log('  showing=false');
else if (line.startsWith('cat /proc/net')) console.log(['tcp', 'tcp6'].map((n) => { try { return fs.readFileSync('/proc/net/' + n, 'utf8'); } catch { return ''; } }).join(''));
else if (line.startsWith('cat ')) console.log(read('flags', ''));
else if (line.startsWith('settings get')) console.log(read('debugged', 'null'));
else if (line.startsWith('settings put')) fs.writeFileSync(at('debugged'), line.split(' ').pop());
else if (line.startsWith('settings delete')) fs.rmSync(at('debugged'), { force: true });
else if (line.startsWith('echo ')) fs.writeFileSync(at('flags'), file[1]);
else if (line.startsWith('rm -f')) fs.rmSync(at('flags'), { force: true });
else if (line.startsWith('am start')) {
  if (read('cut')) process.kill(process.ppid, 'SIGKILL');
  const [, ...flags] = read('flags', '').split(' ');
  const socket = flags.find((f) => f.includes('socket-name=')).split('=')[1];
  const profile = fs.mkdtempSync(at('profile-'));
  const own = ['--headless', '--no-sandbox', '--remote-debugging-port=0', '--user-data-dir=' + profile];
  const child = spawn(${JSON.stringify(chromium.executablePath())}, [...own, ...flags.filter((f) => !f.includes('socket-name=')), read('tab', 'about:blank')], { stdio: 'ignore', detached: true });
  child.unref();
  fs.writeFileSync(at('browser'), JSON.stringify({ socket, profile, pid: child.pid }));
} else if (line.startsWith('am force-stop') && read('browser')) {
  try { process.kill(-JSON.parse(read('browser')).pid, 'SIGKILL'); } catch { }
  fs.rmSync(at('browser'));
}
`;

const versionOf = (major, app) => JSON.stringify({ Browser: 'Chrome/' + major + '.0.0.0', 'Android-Package': app });

const listen = (server) => new Promise((done) => server.listen(0, '127.0.0.1', () => done(server.address().port)));

// A site whose pages also try to reach a server of their own by WebRTC, which knows no proxy.
function site(visits, stun) {
  const away = `<script>(async () => {
    const pc = new RTCPeerConnection({ iceServers: [{ urls: '${stun}' }] });
    pc.createDataChannel('x');
    await pc.setLocalDescription(await pc.createOffer());
  })()</script>`;
  const form = '<form method=post action=/in><label>Email<input name=u type=email></label>' +
    '<label>Password<input name=p type=password></label><button>Sign in</button></form>';
  return http.createServer((req, res) => {
    visits.push(req.url);
    if (req.method === 'POST') {
      let sent = '';
      req.on('data', (d) => { sent += d; });
      req.on('end', () => {
        fs.writeFileSync(at('sent'), sent);
        res.writeHead(302, { location: '/home', 'set-cookie': 'seat=1' }).end();
      });
      return;
    }
    res.setHeader('content-type', 'text/html');
    res.end((req.url === '/home' ? '<h1>Welcome</h1>' : form) + away);
  });
}

// adb's server: one socket on the phone, under the name the browser was started with.
const adbServer = net.createServer((conn) => {
  let got = Buffer.alloc(0);
  conn.on('error', () => {});
  const listenIn = (chunk) => {
    got = Buffer.concat([got, chunk]);
    const size = parseInt(got.subarray(0, 4).toString(), 16);
    if (got.length < 4 || got.length < 4 + size) return;
    const word = got.subarray(4, 4 + size).toString();
    got = got.subarray(4 + size);
    if (word.startsWith('host:transport:')) return void conn.write('OKAY');
    const browser = JSON.parse(read('browser') || '{}');
    const says = path.join(browser.profile || state, 'DevToolsActivePort');
    if (word !== 'localabstract:' + browser.socket || !fs.existsSync(says)) return void conn.end('FAIL0004none');
    const [port, inside] = fs.readFileSync(says, 'utf8').split('\n');
    conn.off('data', listenIn);
    conn.once('data', (first) => {
      const asked = first.toString('latin1');
      if (asked.startsWith('GET /json/version ')) {
        // As the real one, it leaves the connection open.
        const body = read('version') || versionOf(159, APP);
        return void conn.write('HTTP/1.1 200 OK\r\nContent-Length: ' + body.length + '\r\n\r\n' + body);
      }
      const far = net.connect(Number(port), '127.0.0.1', () => {
        far.write(Buffer.from(asked.replace('/devtools/browser ', inside + ' ').replace('Host: localhost', 'Host: 127.0.0.1:' + port), 'latin1'));
        conn.pipe(far);
        far.pipe(conn);
      });
      far.on('error', () => conn.destroy());
      far.on('close', () => conn.destroy());
      conn.on('close', () => far.destroy());
    });
    conn.write('OKAY');
  };
  conn.on('data', listenIn);
});

// The first line that comes back for `ask`, or nothing when the connection was just ended.
const firstLine = (port, ask) => new Promise((done) => {
  let got = '';
  const conn = net.connect(port, '127.0.0.1', () => conn.write(ask));
  conn.on('data', (d) => { got += d; conn.destroy(); });
  conn.on('error', () => {});
  conn.on('close', () => done(got.split('\r\n')[0]));
});

// The relay lets in one connection, and only the one that knows its path.
async function relayAnswers() {
  const { relay } = require(path.join(worker, 'phone.cjs'));
  const far = await listen(net.createServer((c) => { c.on('error', () => {}); c.once('data', () => c.write('HTTP/1.1 101 In\r\n\r\n')); }));
  const to = new URL(await relay(async () => net.connect(far, '127.0.0.1')));
  const upgrade = (way) => 'GET ' + way + ' HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n';
  const answers = [];
  for (const way of ['/devtools/browser', to.pathname, to.pathname]) answers.push(await firstLine(to.port, upgrade(way)));
  return answers;
}

// Whether the door still counts on a guest that is there, on one that left again, and on one that sends
// more than it was asked for.
async function guests() {
  const door = await require(path.join(worker, 'door.cjs')).openDoor({ listed: [], services: false });
  const word = 'Proxy-Authorization: Basic ' + Buffer.from(door.username + ':' + door.password).toString('base64');
  const answers = [];
  for (const verb of ['GET', 'CONNECT']) {
    for (const does of ['stay', 'leave', 'more']) {
      const guest = door.expect();
      const to = verb === 'GET' ? guest.url : new URL(guest.url).hostname + ':443';
      const conn = net.connect(new URL(door.server).port, '127.0.0.1', () => conn.write(verb + ' ' + to + ' HTTP/1.1\r\nHost: x\r\n' + word + '\r\n\r\n'));
      await guest.came;
      if (does === 'leave') conn.end();
      if (does === 'more') conn.write('GET http://x/ HTTP/1.1\r\n' + word + '\r\n\r\n');
      await new Promise((r) => setTimeout(r, 100));
      answers.push(guest.waits());
      guest.leave();
      conn.destroy();
    }
  }
  return answers;
}

(async () => {
  fs.writeFileSync(at('adb'), ADB, { mode: 0o755 });
  const outside = dgram.createSocket('udp4');
  let packets = 0;
  outside.on('message', () => { packets += 1; });
  await new Promise((done) => outside.bind(0, '0.0.0.0', done));
  const here = Object.values(os.networkInterfaces()).flat().find((i) => i.family === 'IPv4' && !i.internal);
  const visits = [];
  const sitePort = await listen(site(visits, 'stun:' + (here ? here.address : '127.0.0.1') + ':' + outside.address().port));
  const env = { ...process.env, ANDROID_ADB_SERVER_PORT: String(await listen(adbServer)) };

  const app = 'http://localhost:' + sitePort;
  const login = { name: 'test', origins: [app], secrets: { user: 'CANARY-user@example.com', pass: 'CANARY-pass' } };
  const phone = { adb: at('adb'), serial: 'PHONE1', app: APP, uid: UID, note: at('PHONE1.json') };
  const run = (change, requests) => new Promise((done) => {
    const init = { op: 'init', phone: { ...phone, ...change }, policy: { allow: [], allow_private: [app], services: false, target: app }, profiles: [login] };
    const todo = [init, ...requests];
    const answers = [];
    const child = spawn(process.execPath, [path.join(worker, 'worker.cjs')], { stdio: ['pipe', 'pipe', 'inherit'], env });
    child.stdin.on('error', () => {});
    require('readline').createInterface({ input: child.stdout }).on('line', (line) => {
      answers.push(JSON.parse(line));
      const next = todo[answers.length - 1];
      if (next) child.stdin.write(JSON.stringify({ id: answers.length, ...next }) + '\n');
      else child.stdin.end();
    });
    child.on('exit', () => done(answers.slice(1)));
  });
  const left = () => ({ flags: read('flags'), debugged: read('debugged'), browser: read('browser') });
  const said = {};

  fs.writeFileSync(at('debugged'), 'com.example.mine');
  said.signedIn = await run({}, [{ op: 'sign_in' }, { op: 'wait', ms: 1500 }, { op: 'snapshot' }, { op: 'open', url: 'http://localhost:1/' }, { op: 'log' }, { op: 'screenshot' }, { op: 'close' }]);
  said.packets = packets;
  said.sent = read('sent');
  said.left = left();

  // What answers is another app: Android gives its connections another number.
  visits.length = 0;
  [said.stranger] = await run({ uid: UID + 1 }, []);
  fs.writeFileSync(at('version'), versionOf(159, 'com.example.other'));
  [said.other] = await run({}, []);
  fs.writeFileSync(at('version'), versionOf(153, APP));
  [said.old] = await run({}, []);
  fs.rmSync(at('version'));
  // The app has pages open, so somebody uses it. They do not load, since only the test may go out.
  fs.writeFileSync(at('tab'), app + '/somebodys');
  [said.lived_in] = await run({}, []);
  fs.rmSync(at('tab'));
  said.visits = visits;
  said.leftAfter = left();

  // Somebody else's flags stay as they are.
  fs.writeFileSync(at('flags'), '_ --theirs');
  [said.busy] = await run({}, []);
  said.theirs = read('flags');
  fs.rmSync(at('flags'));

  // Killed while the browser starts: the host puts the phone back (`Phone::find`).
  fs.writeFileSync(at('cut'), '1');
  said.killed = await run({}, []);
  said.leftKilled = left();
  said.relay = await relayAnswers();
  said.guests = await guests();
  said.calls = read('calls').trim().split('\n').map((l) => JSON.parse(l));
  console.log(JSON.stringify(said));
  process.exit(0);
})();
