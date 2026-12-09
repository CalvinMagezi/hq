// The Chromium lane: a worker that speaks the same JSON-lines protocol as `hq e2e-worker` (the Ekyuma
// engine, protocol 1) but drives a real Chromium through Playwright. It is the oracle lane and the
// one that can run pages that need scripts. HQ's host starts it only when a run asks for the
// chromium engine; it needs `playwright` and a Chromium installed under ~/.hq/browser/chromium.
//
// Rules it keeps, the same as the engine's:
// - Secrets arrive only in `init`, are typed only on the origins their profile lists, and are
//   scrubbed from everything this process prints (plain, URL-encoded and JSON-escaped forms).
// - A request to any origin the policy does not list is blocked, whatever the page asks for:
//   documents, scripts, images, fetches, websockets. Downloads, popups, permissions and service
//   workers are off.
// - stdout carries protocol lines only. Page text appears only inside `snapshot` and `diff` results.
// - The event log holds origins and paths with queries removed, never page text.
'use strict';
const readline = require('readline');

const PROTOCOL = 1;
const MAX_LINE = 1 << 20;
const DEFAULT_CHARS = 12000;

let playwright;
try {
  playwright = require('playwright');
} catch (e) {
  process.stdout.write(JSON.stringify({ hello: 'ekyuma', protocol: PROTOCOL, engine: 'chromium', error: 'playwright_missing' }) + '\n');
  process.exit(2);
}

const version = (() => {
  try { return 'chromium-playwright-' + require('playwright/package.json').version; } catch { return 'chromium'; }
})();

let browser = null;
let context = null;
let page = null;
let allowed = new Set();
let allowedPrivate = new Set();
let profiles = new Map();
let secrets = []; // [{label, value}]
let epoch = 0;
let lastSnapshot = null;
let log = [];
let lastStatus = null;

function out(obj) {
  process.stdout.write(scrub(JSON.stringify(obj)) + '\n');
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

async function ensureBrowser() {
  if (browser) return;
  const args = process.env.HQ_E2E_NO_SANDBOX ? ['--no-sandbox'] : [];
  browser = await playwright.chromium.launch({ headless: true, args });
  context = await browser.newContext({
    acceptDownloads: false,
    serviceWorkers: 'block',
    permissions: [],
    javaScriptEnabled: true,
    viewport: { width: 1280, height: 800 },
  });
  await context.route('**/*', async (route) => {
    const url = route.request().url();
    if (url.startsWith('data:') || url.startsWith('about:')) return route.continue();
    if (isAllowed(url)) {
      note({ kind: 'request', method: route.request().method(), url: redact(url) });
      return route.continue();
    }
    note({ kind: 'refused', url: redact(url) });
    return route.abort('blockedbyclient');
  });
  await context.routeWebSocket('**/*', (ws) => {
    const url = ws.url().replace(/^ws/, 'http');
    if (isAllowed(url)) ws.connectToServer();
    else { note({ kind: 'refused', url: redact(url) }); ws.close(); }
  });
  // A popup (a page another page opened) is closed at once.
  context.on('page', async (p) => {
    const opener = await p.opener().catch(() => null);
    if (opener) { note({ kind: 'refused', url: 'popup' }); await p.close().catch(() => {}); }
  });
  page = await context.newPage();
  page.on('response', (r) => {
    if (r.request().isNavigationRequest()) {
      lastStatus = r.status();
      note({ kind: 'response', status: r.status(), url: redact(r.url()) });
    }
  });
}

async function takeSnapshot(maxChars) {
  const body = await page.locator('body').ariaSnapshot({ mode: 'ai' });
  epoch += 1;
  const title = await page.title().catch(() => '');
  let text = 'page ' + JSON.stringify(title) + ' ' + redact(page.url()) + ' [epoch ' + epoch + ']\n' + body;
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
  await page.waitForLoadState('networkidle', { timeout: 2000 }).catch(() => {});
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

async function doAct(a) {
  const before = page.url();
  switch (a.type) {
    case 'back':
      await page.goBack({ timeout: 10000 }).catch(() => { throw new Refusal('no_history', 'there is no earlier page'); });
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
  await afterAction();
  return { navigated: page.url() !== before, status: lastStatus, url: redact(page.url()) };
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
      profiles = new Map();
      for (const p of req.profiles || []) {
        profiles.set(p.name, { origins: (p.origins || []).map(originOf).filter(Boolean), secrets: p.secrets || {} });
        for (const [label, value] of Object.entries(p.secrets || {})) {
          if (typeof value === 'string' && value.length > 0) secrets.push({ label, value });
        }
      }
      await ensureBrowser();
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
        note({ kind: 'navigate', url: redact(url) });
        const resp = await page.goto(url, { waitUntil: 'load', timeout: 30000 });
        lastStatus = resp ? resp.status() : null;
        return ok({ navigated: true, status: lastStatus, url: redact(page.url()) });
      }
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
      case 'wait': {
        if (!page.url() || page.url() === 'about:blank') return fail('no_page', 'no page is open');
        const ms = Math.min(30000, Math.max(0, Number(req.ms) || 0));
        const t0 = Date.now();
        await page.waitForTimeout(ms);
        return ok({ changed: false, waited_ms: Date.now() - t0 });
      }
      case 'log':
        return ok({ events: log.slice(Math.max(0, Number(req.since) || 0)) });
      case 'close':
        ok({});
        await browser.close().catch(() => {});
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
  if (browser) await browser.close().catch(() => {});
  process.exit(0);
});
