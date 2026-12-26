// The Chromium lane's one way out: a proxy on this computer's loopback that the browser is told to use
// for everything. The browser's own request hooks are not enough, since a redirect a server answers
// with is followed without asking them. Here every connection is checked, whatever caused it, and a
// name is resolved once: the address that was checked is the address that is used.
'use strict';
const crypto = require('crypto');
const dns = require('dns');
const http = require('http');
const net = require('net');
const { createLink } = require('./link.cjs');

function isPrivateIp(ip) {
  if (net.isIPv6(ip)) {
    const v4 = /^::ffff:(\d+\.\d+\.\d+\.\d+)$/i.exec(ip);
    // Only 2000::/3 is the public internet; the ranges in it that wrap or stand for others are not.
    return v4 ? isPrivateIp(v4[1]) : !/^[23]/.test(ip) || /^(2002:|2001:0?:|2001:db8:)/i.test(ip);
  }
  const [a, b, c] = ip.split('.').map(Number);
  return a === 0 || a === 10 || a === 127 || a >= 224 || (a === 100 && b >= 64 && b < 128) || (a === 169 && b === 254) ||
    (a === 172 && b >= 16 && b < 32) || (a === 192 && (b === 168 || (b === 0 && c === 0))) || (a === 198 && (b === 18 || b === 19));
}

const bare = (host) => host.replace(/^\[|\]$/g, '').toLowerCase();

const publicAddresses = new Map();
// An address of `host` when all it stands for is on the public internet, else null.
function publicAddress(host) {
  const name = bare(host);
  if (!publicAddresses.has(name)) {
    const all = net.isIP(name) ? Promise.resolve([{ address: name }]) : dns.promises.lookup(name, { all: true });
    publicAddresses.set(name, all.then((found) => (found.length > 0 && found.every((a) => !isPrivateIp(a.address)) ? found[0].address : null), () => {
      publicAddresses.delete(name); // a name that did not resolve just now may in a moment
      return null;
    }));
  }
  return publicAddresses.get(name);
}

function portOf(u) {
  return Number(u.port) || (u.protocol === 'https:' ? 443 : 80);
}

// `listed`: origins that may be reached wherever they are. `services`: also public addresses over https.
// `link` is the connection the run is tested over (`link.cjs`).
function openDoor({ listed, services, link = createLink() }) {
  const known = new Set([...listed].map((o) => new URL(o)).map((u) => bare(u.hostname) + ' ' + portOf(u)));
  const user = 'lane';
  const pass = crypto.randomBytes(24).toString('hex');
  const expected = 'Basic ' + Buffer.from(user + ':' + pass).toString('base64');

  async function addressFor(host, port) {
    const name = bare(host);
    if (known.has(name + ' ' + port)) return name.endsWith('.localhost') ? 'localhost' : name;
    return services && port === 443 ? publicAddress(name) : null;
  }

  // A request for an address made up here, held until `leave`: how a run learns who sits at the other end.
  let guest = null;
  function expect() {
    const name = crypto.randomBytes(16).toString('hex') + '.invalid';
    const mine = { name, conn: null, answer: null, over: false };
    const came = new Promise((resolve) => { mine.arrive = resolve; });
    guest = mine;
    return {
      url: 'http://' + name + '/',
      came,
      waits: () => mine.conn !== null && !mine.over,
      leave() { guest = null; if (mine.conn) mine.answer(); },
    };
  }
  // Whether that is what this asks for. Only the first one counts, only while its connection is open, and
  // only when nothing follows the question: more bytes could hide that the other end has left. `answer` ends it.
  function isGuest(host, conn, more, answer) {
    if (!guest || bare(host) !== guest.name) return false;
    const mine = guest;
    if (mine.conn) return conn.destroy(), true;
    Object.assign(mine, { conn, answer, over: more });
    for (const sign of ['data', 'end', 'close', 'error']) conn.on(sign, () => { mine.over = true; });
    conn.resume();
    mine.arrive(true);
    return true;
  }

  const server = http.createServer(async (req, res) => {
    const no = (code) => { res.writeHead(code, code === 407 ? { 'proxy-authenticate': 'Basic realm="lane"' } : {}); res.end(); };
    if (req.headers['proxy-authorization'] !== expected) return no(407);
    let u;
    try { u = new URL(req.url); } catch { return no(400); }
    const more = 'content-length' in req.headers || 'transfer-encoding' in req.headers;
    if (isGuest(u.hostname, req.socket, more, () => no(204))) return;
    const host = u.protocol === 'http:' ? await addressFor(u.hostname, portOf(u)) : null;
    if (!host) return no(403);
    await link.delay();
    // Given up while it waited: its `close` has passed, so nothing would end the request upstream.
    if (res.destroyed || req.socket.destroyed) return;
    if (link.offline) return req.socket.destroy();
    const headers = { ...req.headers };
    delete headers['proxy-authorization'];
    delete headers['proxy-connection'];
    link.add(req.rawHeaders.join('').length);
    const out = http.request({ host, port: portOf(u), method: req.method, path: u.pathname + u.search, headers }, (back) => {
      link.add(back.rawHeaders.join('').length);
      res.writeHead(back.statusCode, back.headers);
      back.pipe(link.pass('down', false)).pipe(res);
    });
    out.on('error', () => (res.headersSent ? res.destroy() : no(502)));
    res.on('close', () => out.destroy());
    req.pipe(link.pass('up', false)).pipe(out);
  });
  server.on('connect', async (req, socket, head) => {
    socket.on('error', () => {});
    const no = (line) => socket.end('HTTP/1.1 ' + line + '\r\ncontent-length: 0\r\n\r\n');
    if (req.headers['proxy-authorization'] !== expected) return no('407 Proxy Authentication Required\r\nproxy-authenticate: Basic realm="lane"');
    const at = req.url.lastIndexOf(':');
    const port = Number(req.url.slice(at + 1));
    if (isGuest(req.url.slice(0, at), socket, head.length > 0, () => no('403 Forbidden'))) return;
    const host = await addressFor(req.url.slice(0, at), port);
    if (!host) return no('403 Forbidden');
    await link.delay();
    if (link.offline || socket.destroyed) return socket.destroy();
    const out = net.connect({ host, port }, () => {
      socket.write('HTTP/1.1 200 Connection Established\r\n\r\n');
      const up = link.pass('up', true);
      up.pipe(out);
      up.write(head);
      out.pipe(link.pass('down', true)).pipe(socket);
      socket.pipe(up);
    });
    out.on('error', () => socket.destroy());
    socket.on('close', () => out.destroy());
  });
  server.on('connection', (socket) => link.track(socket));
  server.on('clientError', (_, socket) => socket.destroy());
  return new Promise((resolve, reject) => {
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      server.unref();
      resolve({ server: 'http://127.0.0.1:' + server.address().port, username: user, password: pass, expect });
    });
  });
}

module.exports = { openDoor, publicAddress };
