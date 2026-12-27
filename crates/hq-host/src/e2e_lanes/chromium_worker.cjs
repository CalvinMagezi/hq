// The Chromium lane: a worker that speaks the same JSON-lines protocol as `hq e2e-worker` (the Ekyuma
// engine, protocol 1) but drives a real Chromium through Playwright. It is the oracle lane and the
// one that can run pages that need scripts. HQ's host starts it only when a run asks for the
// chromium engine, and puts the driver beside it (`setup.rs`). The browser is Playwright's own when it
// is installed, else the Chrome on this computer, started with an empty profile that is thrown away.
// A run on a phone has its browser there instead (`phone.cjs`).
//
// Rules it keeps, the same as the engine's:
// - Secrets arrive only in `init`, are typed only on the origins their profile lists, and are
//   scrubbed from everything this process prints (plain, URL-encoded and JSON-escaped forms).
// - The tab goes only to an origin the policy lists. With `services` off, everything else a page asks
//   for is held to that list too: scripts, images, fetches, websockets. With it on, the page may load
//   what it is built on from public https addresses, and never from this computer or its network.
//   Every connection goes through `door.cjs`, which holds redirects to the same rule.
// - Downloads, popups and permissions are off. Service workers are on only in a run that tests a
//   network (`network` in `init`), so an app that works offline can keep its copy of itself.
// - stdout carries protocol lines only. Page text appears only inside `snapshot` and `diff` results.
// - The event log holds origins and paths with queries removed, never page text.
'use strict';
const readline = require('readline');
const { openDoor, publicAddress } = require('./door.cjs');
const { createLink, NETWORKS } = require('./link.cjs');
const { signIn } = require('./sign_in.cjs');
const { takePicture } = require('./picture.cjs');
const { openPhone, NO_WAY_ROUND } = require('./phone.cjs');

const PROTOCOL = 1;
const MAX_LINE = 1 << 20;
const DEFAULT_CHARS = 12000;
// A whole sign-in answers within this, inside the 60 s the host waits for any reply.
const SIGN_IN_MS = 52000;
// How much slower than this computer the processor of a weak phone is taken to be.
const WEAK_CPU = 6;
// A small cheap Android phone: the narrow screen, not the flagship's.
const WEAK_SCREEN = { viewport: { width: 360, height: 800 }, deviceScaleFactor: 2 };

// The owner's own Playwright first, then the driver HQ fetched.
let playwright;
let driver = '';
for (const name of ['playwright', 'playwright-core', './driver/node_modules/playwright-core']) {
  try {
    playwright = require(name);
    driver = name;
    break;
  } catch { /* the next one */ }
}
if (!playwright) {
  process.stdout.write(JSON.stringify({ hello: 'ekyuma', protocol: PROTOCOL, engine: 'chromium', error: 'playwright_missing' }) + '\n');
  process.exit(2);
}

const version = (() => {
  try { return 'chromium-playwright-' + require(driver + '/package.json').version; } catch { return 'chromium'; }
})();

let browser = null;
let phone = null; // the phone the tab is on, when it is not on this computer
let context = null;
let page = null;
let allowed = new Set();
let allowedPrivate = new Set();
let services = false;
let device = 'desktop'; // or 'phone', or 'weak_phone': its screen size, touch and user agent
let network = null; // the run's connection, one of NETWORKS, when the run tests one
const link = createLink();
let requests = 0; // counted on a flaky network, to fail every fourth
let target = ''; // the app's own address
let sentElsewhere = null; // the origin a page tried to move the tab to, off the list
let stopped = new Set(); // origins a page asked for and did not get, since the last reply
let profiles = new Map();
let secrets = []; // [{label, value}]
let epoch = 0;
let lastSnapshot = null;
let log = [];
let lastStatus = null;

// `picture` is base64 that goes in where `obj` says `__picture__`. It is kept out of the scrub, which
// reads text: a short login could match by chance inside it and break the picture.
function out(obj, picture) {
  const line = scrub(JSON.stringify(obj));
  process.stdout.write((picture ? line.replace('__picture__', () => picture) : line) + '\n');
}

function forms(value) {
  const set = new Set([value, encodeURIComponent(value), JSON.stringify(value).slice(1, -1)]);
  set.add(value.replace(/ /g, '+'));
  set.add(encodeURIComponent(value).replace(/%20/g, '+'));
  return [...set].filter((s) => s.length > 0);
}

// Replaces every secret value, in every form it could appear in, with its label.
function scrub(text) {
  let t = text;
  for (const { label, value } of secrets) {
    for (const f of forms(value)) t = t.split(f).join('[secret:' + label + ']');
  }
  return t;
}

function originOf(url) {
  try {
    const u = new URL(url);
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return null;
    return u.origin;
  } catch {
    return null;
  }
}

function isAllowed(url) {
  const o = originOf(url);
  return o !== null && (allowed.has(o) || allowedPrivate.has(o));
}

// Whether a page may load `url` for itself: a listed origin, or a service it is built on.
async function mayLoad(url) {
  if (isAllowed(url)) return true;
  if (!services) return false;
  try {
    const u = new URL(url);
    return u.protocol === 'https:' && (u.port === '' || u.port === '443') && (await publicAddress(u.hostname)) !== null;
  } catch {
    return false;
  }
}

function stop(url) {
  note({ kind: 'refused', url: redact(url) });
  const o = originOf(url);
  if (o && stopped.size < 12) stopped.add(o);
}

// What the page was refused since the last reply, for the tester to name to the owner.
function withStopped(result) {
  if (stopped.size > 0) result.refused_origins = [...stopped];
  stopped = new Set();
  return result;
}

// Origin and path only: a query can carry a token.
function redact(url) {
  try {
    const u = new URL(url);
    return u.origin + u.pathname.replace(/\/[A-Za-z0-9_-]{24,}(?=\/|$)/g, '/:token') + (u.search ? '?[query]' : '');
  } catch {
    return '[unparsable url]';
  }
}

function note(ev) {
  if (log.length < 5000) log.push(ev);
}

class Refusal extends Error {
  constructor(code, message) {
    super(message);
    this.code = code;
  }
}

// The door, as the driver is told of it.
const way = ({ server, username, password }) => ({ server, username, password });

// Playwright's own Chromium, or the Chrome that is installed. Either starts with an empty profile.
async function launch(door) {
  // Loopback too goes through the door, and nothing goes round it.
  const args = ['--proxy-bypass-list=<-loopback>', ...NO_WAY_ROUND];
  if (process.env.HQ_E2E_NO_SANDBOX) args.push('--no-sandbox');
  for (const channel of [undefined, 'chrome', 'msedge']) {
    try {
      return await playwright.chromium.launch({ headless: true, args, channel, proxy: way(door) });
    } catch (e) {
      if (process.env.HQ_E2E_DEBUG) console.error(e);
    }
  }
  throw new Refusal('no_browser', 'no browser starts on this computer: install Google Chrome, then ask again');
}

// The browser for tests on a phone (`phone.cjs`), and what its private context is made with.
async function launchOnPhone(door, asked) {
  phone = await openPhone({ ...asked, door, Refusal });
  const onPhone = await playwright.chromium.connectOverCDP(phone.endpoint, { timeout: 20000 });
  return [onPhone, { viewport: null, proxy: { ...way(door), server: 'http://127.0.0.1:' + phone.doorOnPhone } }];
}

async function ensureBrowser(asked) {
  if (browser) return;
  const door = await openDoor({ listed: [...allowed, ...allowedPrivate], services, link });
  // Playwright's own description of an Android phone: size, touch, pixel ratio and user agent.
  const pixel = playwright.devices['Pixel 7'];
  let where = device === 'desktop' ? { viewport: { width: 1280, height: 800 } }
    : device === 'phone' ? pixel : { ...pixel, ...WEAK_SCREEN };
  if (asked) [browser, where] = await launchOnPhone(door, asked);
  else browser = await launch(door);
  context = await browser.newContext({
    acceptDownloads: false,
    serviceWorkers: network ? 'allow' : 'block',
    permissions: [],
    javaScriptEnabled: true,
    ...where,
  });
  // Before the rules below, which would not let the page of the proof through.
  const first = await context.newPage();
  if (phone) await phone.prove(first);
  note({ kind: 'screen', device: phone ? 'phone' : device, ...where.viewport });
  await context.route('**/*', async (route) => {
    const url = route.request().url();
    if (url.startsWith('data:') || url.startsWith('about:')) return route.continue();
    const request = route.request();
    // The tab itself goes only to a listed origin, whatever a page asks for.
    const moves = request.isNavigationRequest() && !request.frame().parentFrame();
    if (moves ? isAllowed(url) : await mayLoad(url)) {
      if (link.mode === 'flaky' && ++requests % 4 === 0) {
        note({ kind: 'dropped', url: redact(url) });
        return route.abort('connectionreset');
      }
      note({ kind: 'request', method: request.method(), url: redact(url) });
      return route.continue();
    }
    if (moves) sentElsewhere = originOf(url);
    stop(url);
    return route.abort('blockedbyclient');
  });
  await context.routeWebSocket('**/*', async (ws) => {
    const url = ws.url().replace(/^ws/, 'http');
    if (await mayLoad(url)) ws.connectToServer();
    else { stop(url); ws.close(); }
  });
  // A popup (a page another page opened) is closed at once.
  context.on('page', async (p) => {
    const opener = await p.opener().catch(() => null);
    if (opener) { note({ kind: 'refused', url: 'popup' }); await p.close().catch(() => {}); }
  });
  page = first;
  if (device === 'weak_phone') {
    const cdp = await context.newCDPSession(page);
    const slow = () => cdp.send('Emulation.setCPUThrottlingRate', { rate: WEAK_CPU });
    await slow();
    // A move to another process forgets it.
    page.on('framenavigated', (f) => { if (!f.parentFrame()) slow().catch(() => {}); });
  }
  if (network) await setNetwork(network);
  // A redirect is followed without the route above: a tab that ended up off the list is emptied.
  page.on('framenavigated', (f) => {
    const url = f.url();
    if (f.parentFrame() || isAllowed(url) || originOf(url) === null) return;
    sentElsewhere = originOf(url);
    stop(url);
    page.goto('about:blank').catch(() => {});
  });
  page.on('response', (r) => {
    if (r.request().isNavigationRequest()) {
      lastStatus = r.status();
      note({ kind: 'response', status: r.status(), url: redact(r.url()) });
    }
  });
}

// Ends the browser. On a phone it is the test browser that stops, and its way out goes.
async function end() {
  const [was, on] = [browser, phone];
  browser = null;
  phone = null;
  if (was) await was.close().catch(() => {});
  if (on) await on.close();
}

function onList() {
  if (sentElsewhere) {
    const to = sentElsewhere;
    sentElsewhere = null;
    throw new Refusal('sent_elsewhere', 'the page sent the browser to ' + to + ', which is not one of this run\'s addresses. If that is right, start a run that lists it too');
  }
  if (originOf(page.url()) !== null && !isAllowed(page.url())) throw new Refusal('sent_elsewhere', 'the browser is not on one of this run\'s addresses');
}

// Changes the connection mid-run. The page is told when it goes and comes back, as on a phone.
async function setNetwork(mode) {
  link.set(mode);
  requests = 0;
  await context.setOffline(mode === 'offline');
  note({ kind: 'network', network: mode });
}

// How long a page gets to arrive, and to fall quiet after an action.
const slowed = () => link.mode !== 'online' && link.mode !== 'offline';

// What the run has sent and received so far, in KB: what it would cost on mobile data.
const dataKb = () => Math.ceil(link.bytes() / 1024);

// The `ai` form leaves the name off a link or button whose icon takes the pointer cursor, though
// the control has one. It is read from the element, so that no control reads as unnamed by mistake.
const NAMELESS = /^(\s*- (?:link|button|tab|menuitem))((?: \[[^\]]*\])*? \[ref=((?:f\d+)?e\d+)\](?: \[[^\]]*\])*)(:?)$/;

async function withNames(body) {
  const lines = body.split('\n');
  let asked = 0;
  for (let i = 0; i < lines.length && asked < 40; i++) {
    const found = NAMELESS.exec(lines[i]);
    if (!found) continue;
    asked += 1;
    const name = await page.locator('aria-ref=' + found[3])
      .evaluate((el) => (el.getAttribute('aria-label') || el.innerText || el.getAttribute('title') || '').replace(/\s+/g, ' ').trim().slice(0, 80), null, { timeout: 500 })
      .catch(() => '');
    if (name) lines[i] = found[1] + ' ' + JSON.stringify(name) + found[2] + found[4];
  }
  return lines.join('\n');
}

async function takeSnapshot(maxChars) {
  onList();
  const body = await withNames(await page.locator('body').ariaSnapshot({ mode: 'ai' }));
  epoch += 1;
  const title = await page.title().catch(() => '');
  // Before the cut below, which could otherwise leave the first half of a value on the last line.
  let text = scrub('page ' + JSON.stringify(title) + ' ' + redact(page.url()) + ' [epoch ' + epoch + ']\n' + body);
  lastSnapshot = text;
  const cap = Math.max(500, Math.min(maxChars || DEFAULT_CHARS, 40000));
  if (text.length > cap) text = text.slice(0, cap) + '\n[truncated at ' + cap + ' characters]';
  return text;
}

function diffLines(before, after) {
  const b = new Set((before || '').split('\n'));
  const a = new Set(after.split('\n'));
  const added = after.split('\n').filter((l) => !b.has(l));
  const removed = (before || '').split('\n').filter((l) => !a.has(l));
  return { added, removed };
}

async function afterAction() {
  await page.waitForLoadState('domcontentloaded', { timeout: 5000 }).catch(() => {});
  await page.waitForLoadState('networkidle', { timeout: slowed() ? 10000 : 2000 }).catch(() => {});
}

function locatorFor(reference) {
  if (!/^[A-Za-z0-9-]{1,40}$/.test(reference)) throw new Refusal('ref_malformed', 'a reference is the code in square brackets on a line of the last look');
  return page.locator('aria-ref=' + reference);
}

async function resolve(reference) {
  const loc = locatorFor(reference);
  let n = 0;
  try { n = await loc.count(); } catch { n = 0; }
  if (n === 0) throw new Refusal('ref_stale', 'that reference is not on the page now: look again');
  return loc.first();
}

// What a reader of the page can tell: roles, names, states and what fields hold, without the marks
// that a press alone moves. Read only to see whether an action changed anything, and never sent.
// The `ai` form, because the other one forgets the reference codes of the last look.
const shape = () => page.locator('body').ariaSnapshot({ mode: 'ai', timeout: 3000 })
  .then((t) => t.replace(/ \[(ref=\w+|active|cursor=pointer)\]/g, ''))
  .catch(() => null);

// The actions that should show something. A fill always does, and `back` moves.
const SHOULD_SHOW = new Set(['click', 'submit', 'check', 'select', 'press']);

// Whether the page reads differently than `was`, and how long after `since` that was first seen. A
// late answer is waited for, longer on a slow link: a part of the app may still be on its way. A
// page between two addresses cannot be read, so it is asked again. `changed` is null when the page
// could not be read.
async function changedSince(was, since) {
  const limit = slowed() ? 8000 : 3000;
  for (;;) {
    const now = was === null ? null : await shape();
    const ms = Date.now() - since;
    if (was === null) return { changed: null, ms };
    if (now !== null && now !== was) return { changed: true, ms };
    if (ms >= limit) return { changed: now === null ? null : false, ms };
    await page.waitForTimeout(400);
  }
}

async function doAct(a) {
  const before = page.url();
  const was = SHOULD_SHOW.has(a.type) ? await shape() : null;
  const since = Date.now();
  switch (a.type) {
    case 'back':
      await page.goBack({ waitUntil: 'domcontentloaded', timeout: slowed() ? 30000 : 10000 }).catch((e) => {
        throw loadFailure(e, 30) || new Refusal('no_history', 'there is no earlier page');
      });
      break;
    case 'click': {
      const el = await resolve(a.reference);
      await el.click({ timeout: 10000 });
      note({ kind: 'action', verb: 'click' });
      break;
    }
    case 'submit': {
      const el = await resolve(a.reference);
      await el.evaluate((n) => { const f = n.closest('form'); if (f) f.requestSubmit(); else n.click(); });
      note({ kind: 'action', verb: 'submit' });
      break;
    }
    case 'fill': {
      const el = await resolve(a.reference);
      await el.fill(String(a.text ?? ''), { timeout: 10000 });
      note({ kind: 'action', verb: 'fill' });
      break;
    }
    case 'fill_secret': {
      const profile = profiles.get(a.profile);
      if (!profile) throw new Refusal('unknown_profile', 'there is no such profile in this lane');
      if (!Object.prototype.hasOwnProperty.call(profile.secrets, a.secret)) throw new Refusal('unknown_secret', 'the profile has no such secret');
      const o = originOf(page.url());
      if (!o || !profile.origins.includes(o)) throw new Refusal('secret_origin', 'this page is not on an origin the profile lists');
      const el = await resolve(a.reference);
      await el.fill(profile.secrets[a.secret], { timeout: 10000 });
      note({ kind: 'action', verb: 'fill_secret', target: a.profile + '/' + a.secret });
      break;
    }
    case 'select': {
      const el = await resolve(a.reference);
      await el.selectOption({ label: String(a.option) }, { timeout: 10000 }).catch(async () => {
        await el.selectOption(String(a.option), { timeout: 10000 }).catch(() => { throw new Refusal('unknown_option', 'the control has no such option'); });
      });
      note({ kind: 'action', verb: 'select' });
      break;
    }
    case 'check': {
      const el = await resolve(a.reference);
      await el.setChecked(Boolean(a.checked), { timeout: 10000 });
      note({ kind: 'action', verb: 'check' });
      break;
    }
    case 'press': {
      const el = await resolve(a.reference);
      await el.press(String(a.key), { timeout: 10000 });
      note({ kind: 'action', verb: 'press' });
      break;
    }
    default:
      throw new Refusal('bad_request', 'unknown action type');
  }
  // Watched while the network settles: timed afterwards, a page that answered at once would read
  // as slow for as long as anything else was still loading.
  const answer = SHOULD_SHOW.has(a.type) ? changedSince(was, since).catch(() => ({ changed: null, ms: 0 })) : null;
  await afterAction();
  onList();
  // The browser's own error page: the action was taken, and the page it led to never arrived.
  if (page.url().startsWith('chrome-error:')) {
    if (link.offline) throw new Refusal('offline', 'the run is offline and the app kept no copy of the page that action leads to');
    throw new Refusal('no_answer', 'the page that action leads to did not load: the connection failed or nothing answers there');
  }
  const result = { navigated: page.url() !== before, status: lastStatus, url: redact(page.url()), data_kb: dataKb() };
  if (answer) {
    let seen = await answer;
    if (result.navigated && seen.changed !== true) seen = { changed: true, ms: Date.now() - since };
    // Something that arrived after the watch gave up, but before the network went quiet.
    if (seen.changed === false) {
      const now = await shape();
      if (now !== null && now !== was) seen = { changed: true, ms: Date.now() - since };
    }
    if (seen.changed !== null) {
      result.changed = seen.changed;
      result.answered_ms = seen.ms;
    }
  }
  return withStopped(result);
}

// What a page that did not arrive means on this run's connection, or nothing when it is not that.
function loadFailure(e, waited) {
  const message = String(e && e.message);
  if (link.offline) return new Refusal('offline', 'the run is offline and the app kept no copy of this page to show');
  if (slowed() && e && e.name === 'TimeoutError') return new Refusal('too_slow', 'the page had not arrived after ' + waited + ' s on this network. It is still loading: wait, then look again');
  if (link.mode === 'flaky' && /ERR_CONNECTION_RESET/.test(message)) return new Refusal('dropped', 'the connection dropped while the page was loading, as it does on this network: open it again');
  if (/ERR_NAME_NOT_RESOLVED|ERR_CONNECTION|ERR_TUNNEL|ERR_ADDRESS/.test(message)) return new Refusal('no_answer', 'nothing answers at that address from this computer');
  return null;
}

async function goTo(url) {
  note({ kind: 'navigate', url: redact(url) });
  sentElsewhere = null;
  try {
    // Not `load`: one slow picture or tracker would hold the page back for half a minute.
    const resp = await page.goto(url, { waitUntil: 'domcontentloaded', timeout: slowed() ? 45000 : 30000 });
    lastStatus = resp ? resp.status() : null;
  } catch (e) {
    onList();
    throw loadFailure(e, 45) || e;
  }
  await page.waitForLoadState('load', { timeout: 5000 }).catch(() => {});
  onList();
}

// `sign_in`: the whole form in one step. The reply is one word and an address, nothing the page wrote.
// Watches what the page sends once a login is on its way: the form's own post, or the page it opens.
function watchSending() {
  const open = new Set();
  let failed = false;
  let on = false;
  // A lost picture says nothing about the login; a lost post or page does.
  const matters = (r) => on && (r.method() !== 'GET' || r.isNavigationRequest());
  // Anything the page still waits for may be the answer on its way. A stream never ends.
  const sent = (r) => { if (on && r.resourceType() !== 'eventsource') open.add(r); };
  const done = (r) => open.delete(r);
  const lost = (r) => {
    open.delete(r);
    // Refused by this worker (`BLOCKED_BY_CLIENT`) or given up by the page (`ABORTED`) is not the link.
    if (matters(r) && /DISCONNECTED|CONNECTION|EMPTY_RESPONSE|TUNNEL|TIMED_OUT|NOT_RESOLVED|UNREACHABLE|ERR_FAILED/.test(r.failure()?.errorText || '')) failed = true;
  };
  page.on('request', sent);
  page.on('requestfinished', done);
  page.on('requestfailed', lost);
  return {
    sending: () => { on = true; },
    failed: () => failed,
    waiting: () => open.size > 0,
    stop: () => { page.off('request', sent); page.off('requestfinished', done); page.off('requestfailed', lost); },
  };
}

async function doSignIn(req) {
  const until = Date.now() + SIGN_IN_MS;
  const names = [...profiles.keys()];
  const name = req.profile ? String(req.profile) : names.length === 1 ? names[0] : '';
  const profile = profiles.get(name);
  if (!profile) throw new Refusal('unknown_profile', names.length ? 'name one of this lane\'s logins: ' + names.join(', ') : 'this lane was started without a login');
  const { user, pass } = profile.secrets;
  if (typeof user !== 'string' || typeof pass !== 'string') throw new Refusal('unknown_secret', 'that login has no user and pass');
  // With no page open yet, the app's own address is where its sign-in starts.
  const url = req.url ? String(req.url) : page.url() === 'about:blank' ? target : '';
  if (url) await goTo(url);
  sentElsewhere = null;
  const watch = watchSending();
  const outcome = await signIn(page, name, { user, pass }, {
    Refusal,
    until,
    slow: slowed,
    sending: watch.sending,
    failed: watch.failed,
    waiting: watch.waiting,
    checkSite: (url) => {
      const o = originOf(url);
      if (!o || !profile.origins.includes(o)) throw new Refusal('secret_origin', 'this page is not on a site the login is for');
    },
    checkTarget: (url) => {
      const o = originOf(url);
      if (!o || !(profile.origins.includes(o) || isAllowed(url))) throw new Refusal('secret_origin', 'the form on this page sends what is typed to another site');
    },
  }).finally(watch.stop);
  onList();
  note({ kind: 'action', verb: 'sign_in', target: name, outcome });
  return withStopped({ outcome, login: name, url: redact(page.url()), data_kb: dataKb() });
}

async function handle(req) {
  const id = req.id === undefined ? null : req.id;
  const ok = (result) => out({ id, ok: true, result });
  const fail = (code, message) => out({ id, ok: false, error: { code, message } });
  try {
    if (req.op === 'init') {
      if (browser) return fail('already_initialized', 'init was already sent');
      const pol = req.policy || {};
      allowed = new Set((pol.allow || []).map(originOf).filter(Boolean));
      allowedPrivate = new Set((pol.allow_private || []).map(originOf).filter(Boolean));
      services = pol.services === true;
      device = ['phone', 'weak_phone'].includes(pol.device) ? pol.device : 'desktop';
      network = Object.prototype.hasOwnProperty.call(NETWORKS, pol.network) ? pol.network : null;
      target = String(pol.target || '');
      profiles = new Map();
      for (const p of req.profiles || []) {
        profiles.set(p.name, { origins: (p.origins || []).map(originOf).filter(Boolean), secrets: p.secrets || {} });
        for (const [label, value] of Object.entries(p.secrets || {})) {
          if (typeof value === 'string' && value.length > 0) secrets.push({ label, value });
        }
      }
      try {
        await ensureBrowser(req.phone);
      } catch (e) {
        await end();
        throw e;
      }
      return ok({ profiles: profiles.size });
    }
    if (!browser) return fail('not_initialized', 'send init first');
    switch (req.op) {
      case 'open': {
        const url = String(req.url || '');
        if (!isAllowed(url)) {
          note({ kind: 'refused', url: redact(url) });
          return fail('refused_origin_not_allowed', 'that origin is not on this lane\'s list');
        }
        await goTo(url);
        return ok(withStopped({ navigated: true, status: lastStatus, url: redact(page.url()), data_kb: dataKb() }));
      }
      case 'sign_in':
        if (req.url && !isAllowed(String(req.url))) return fail('refused_origin_not_allowed', 'that origin is not on this lane\'s list');
        return ok(await doSignIn(req));
      case 'snapshot':
        if (!page.url() || page.url() === 'about:blank') return fail('no_page', 'no page is open');
        return ok({ text: await takeSnapshot(req.max_chars) });
      case 'diff': {
        if (!page.url() || page.url() === 'about:blank') return fail('no_page', 'no page is open');
        const before = lastSnapshot;
        const now = await takeSnapshot(req.max_chars);
        const d = diffLines(before, now);
        return ok({ text: d.added.length + d.removed.length === 0 ? '(no change)' : d.removed.map((l) => '- ' + l).concat(d.added.map((l) => '+ ' + l)).join('\n') });
      }
      case 'act':
        if (!page.url() || page.url() === 'about:blank') return fail('no_page', 'no page is open');
        return ok(await doAct(req.action || {}));
      case 'screenshot': {
        if (!page.url() || page.url() === 'about:blank') return fail('no_page', 'no page is open');
        onList();
        const element = req.reference ? await resolve(String(req.reference)) : null;
        const shot = await takePicture(page, { element, secrets: secrets.map((s) => s.value), Refusal });
        onList();
        note({ kind: 'screenshot', width: shot.width, height: shot.height, covered: shot.covered });
        return out({ id, ok: true, result: { data_b64: '__picture__', width: shot.width, height: shot.height, covered: shot.covered, url: redact(page.url()) } }, shot.data);
      }
      case 'wait': {
        if (!page.url() || page.url() === 'about:blank') return fail('no_page', 'no page is open');
        const ms = Math.min(30000, Math.max(0, Number(req.ms) || 0));
        const t0 = Date.now();
        await page.waitForTimeout(ms);
        return ok({ changed: false, waited_ms: Date.now() - t0, data_kb: dataKb() });
      }
      case 'network':
        if (!network) return fail('bad_request', 'this run was not started to test a network: start one with `network`');
        if (!Object.prototype.hasOwnProperty.call(NETWORKS, req.network)) return fail('bad_request', 'network is ' + Object.keys(NETWORKS).join(', '));
        await setNetwork(req.network);
        return ok({ network: req.network, data_kb: dataKb() });
      case 'log':
        return ok({ events: log.slice(Math.max(0, Number(req.since) || 0)) });
      case 'close':
        // Before the answer: the host ends this process once it has it.
        if (phone) await end();
        ok({ data_kb: dataKb() });
        await end();
        process.exit(0);
        return;
      default:
        return fail('bad_request', 'not a request this worker understands');
    }
  } catch (e) {
    if (e instanceof Refusal) return fail(e.code, e.message);
    // Playwright messages can quote page text or selectors: say only that the step failed. A person
    // debugging by hand can set HQ_E2E_DEBUG to read the real error on stderr.
    if (process.env.HQ_E2E_DEBUG) console.error(e);
    return fail('step_failed', 'the browser could not do that step: ' + String(e && e.name ? e.name : 'Error'));
  }
}

out({ hello: 'ekyuma', protocol: PROTOCOL, version, engine: 'chromium' });

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
let chain = Promise.resolve();
rl.on('line', (line) => {
  chain = chain.then(async () => {
    if (line.length > MAX_LINE) {
      out({ id: null, ok: false, error: { code: 'line_too_long', message: 'request line is too long' } });
      process.exit(1);
    }
    let req;
    try { req = JSON.parse(line); } catch {
      return out({ id: null, ok: false, error: { code: 'bad_request', message: 'not a request this worker understands' } });
    }
    await handle(req);
  });
});
rl.on('close', async () => {
  await chain;
  await end();
  process.exit(0);
});
