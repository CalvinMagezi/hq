// Runs one device-run request on the machine it is on: a build or test command, then steps in a
// real browser (Mobile Safari on an iOS Simulator, Edge on Windows), with pictures. No
// dependencies, only the WebDriver protocol. Request format: docs/DEVICE_RUNS.md.
import { spawn, spawnSync } from 'node:child_process';
import { appendFileSync, createWriteStream, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const PORT = 4723;
const ELEMENT = 'element-6066-11e4-a52e-4f735466cecf';
const WAIT_MS = Number(process.env.DEVICE_RUN_WAIT_MS || 20_000);
const ON = ['iphone', 'ipad', 'windows', 'linux'];
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

const platform = process.env.DEVICE_RUN_ON;
const requestPath = process.env.DEVICE_RUN_REQUEST || '.device-run.json';
const out = resolve(process.env.DEVICE_RUN_OUT || 'device-run-out');

const report = { on: platform, ok: true, steps: [], pictures: [], page_errors: [], page_text: '' };
const children = [];
let session = null;
let udid = null;

/** Every step, checked before anything starts, so a typo costs seconds and not a booted device. */
export function parseRequest(text) {
  const request = JSON.parse(text);
  const steps = [...(request.steps || [])];
  if (request.url) steps.unshift({ open: request.url });
  if (request.url && !request.steps) steps.push({ shot: 'page' });
  const verbs = ['open', 'see', 'gone', 'click', 'type', 'press', 'wait', 'shot', 'screen', 'install'];
  for (const step of steps) {
    const found = verbs.filter((verb) => verb in step);
    if (found.length !== 1) throw new Error(`a step needs exactly one of ${verbs.join(', ')}: ${JSON.stringify(step)}`);
    if (found[0] === 'type' && !step.into) throw new Error(`type needs "into": ${JSON.stringify(step)}`);
  }
  if (!request.run && !steps.length) throw new Error('the request has no "run", "url" or "steps"');
  const shell = request.shell || 'bash';
  if (!['bash', 'pwsh'].includes(shell)) throw new Error('"shell" is bash or pwsh');
  return { run: request.run, serve: request.serve, shell, steps };
}

function shellArgs(shell, command) {
  return shell === 'pwsh' ? ['pwsh', ['-NoProfile', '-Command', command]] : ['bash', ['-eo', 'pipefail', '-c', command]];
}

function start(command, args, log) {
  const file = createWriteStream(join(out, log));
  const child = spawn(command, args, { stdio: ['ignore', 'pipe', 'pipe'], detached: process.platform !== 'win32' });
  child.stdout.pipe(file, { end: false });
  child.stderr.pipe(file, { end: false });
  child.on('error', (error) => file.write(`${error}\n`));
  children.push(child);
  return child;
}

function stopChildren() {
  for (const child of children) {
    if (child.exitCode !== null || !child.pid) continue;
    if (process.platform === 'win32') spawnSync('taskkill', ['/pid', String(child.pid), '/t', '/f']);
    else {
      try {
        process.kill(-child.pid, 'SIGKILL');
      } catch {
        child.kill('SIGKILL');
      }
    }
  }
}

function must(command, args) {
  const done = spawnSync(command, args, { encoding: 'utf8', maxBuffer: 32 * 1024 * 1024 });
  if (done.status !== 0) throw new Error(`${command} ${args.join(' ')}: ${done.error || done.stderr}`);
  return done.stdout;
}

/** Runs the request's command, showing its output in the job log and keeping it in run.log. */
function runCommand(request) {
  return new Promise((done, fail) => {
    const [command, args] = shellArgs(request.shell, request.run);
    const child = start(command, args, 'run.log');
    child.stdout.pipe(process.stdout, { end: false });
    child.stderr.pipe(process.stderr, { end: false });
    child.on('error', fail);
    child.on('close', (code) => (code === 0 ? done() : fail(new Error(`"run" ended with code ${code}`))));
  });
}

/** The newest available simulator of the family, booted. */
function bootSimulator(family) {
  const listed = JSON.parse(must('xcrun', ['simctl', 'list', 'devices', 'available', '--json'])).devices;
  const version = (runtime) => (runtime.match(/iOS-(\d+)-(\d+)/) || [0, 0, 0]).slice(1).map(Number);
  const runtimes = Object.keys(listed)
    .filter((runtime) => runtime.includes('.iOS-'))
    .sort((a, b) => version(b)[0] - version(a)[0] || version(b)[1] - version(a)[1]);
  for (const runtime of runtimes) {
    const device = listed[runtime].find((d) => d.name.startsWith(family === 'ipad' ? 'iPad' : 'iPhone'));
    if (!device) continue;
    console.log(`Booting ${device.name}, ${runtime.split('.').pop()}`);
    report.device = `${device.name}, ${runtime.split('.').pop()}`;
    if (device.state !== 'Booted') must('xcrun', ['simctl', 'boot', device.udid]);
    must('xcrun', ['simctl', 'bootstatus', device.udid, '-b']);
    return device.udid;
  }
  throw new Error(`no ${family} simulator on this machine`);
}

async function driver(method, path, body) {
  const reply = await fetch(`http://127.0.0.1:${PORT}${path}`, {
    method,
    headers: { 'content-type': 'application/json' },
    body: body && JSON.stringify(body),
    signal: AbortSignal.timeout(180_000),
  });
  const { value } = await reply.json();
  if (!reply.ok) throw new Error(value?.message || value?.error || `WebDriver ${reply.status}`);
  return value;
}

const inSession = (method, path, body) => driver(method, `/session/${session}${path}`, body);
const script = (source, ...args) => inSession('POST', '/execute/sync', { script: source, args });

function driverFor(on) {
  if (on === 'iphone' || on === 'ipad') {
    udid = bootSimulator(on);
    return {
      command: 'safaridriver',
      args: ['-p', String(PORT)],
      capabilities: {
        browserName: 'Safari',
        platformName: 'iOS',
        'safari:useSimulator': true,
        'safari:deviceUDID': udid,
      },
    };
  }
  const windows = on === 'windows';
  const binary = windows
    ? join(process.env.EdgeWebDriver || '', 'msedgedriver.exe')
    : process.env.DEVICE_RUN_CHROMEDRIVER || 'chromedriver';
  const options = { args: windows ? ['--start-maximized'] : ['--window-size=1280,800'] };
  if (!windows) {
    options.args.push('--headless=new', '--no-sandbox');
    if (process.env.DEVICE_RUN_CHROME) options.binary = process.env.DEVICE_RUN_CHROME;
  }
  return {
    command: binary,
    args: [`--port=${PORT}`],
    capabilities: { browserName: windows ? 'MicrosoftEdge' : 'chrome', [windows ? 'ms:edgeOptions' : 'goog:chromeOptions']: options },
  };
}

/** A driver on a cold machine can take a good while before it listens. */
async function listening(child) {
  const end = Date.now() + 90_000;
  while (Date.now() < end) {
    if (child.exitCode !== null) throw new Error(`the browser driver ended with code ${child.exitCode}`);
    try {
      await fetch(`http://127.0.0.1:${PORT}/status`, { signal: AbortSignal.timeout(2000) });
      return;
    } catch {
      await sleep(500);
    }
  }
  throw new Error('the browser driver did not start within 90 seconds');
}

async function openSession(on) {
  const { command, args, capabilities } = driverFor(on);
  await listening(start(command, args, 'driver.log'));
  let last;
  // The first session on a cold simulator often times out once or twice.
  for (let attempt = 1; attempt <= 6; attempt += 1) {
    await sleep(attempt * 1000);
    try {
      const made = await driver('POST', '/session', { capabilities: { alwaysMatch: capabilities } });
      session = made.sessionId;
      report.browser = `${made.capabilities.browserName} ${made.capabilities.browserVersion}`;
      return;
    } catch (error) {
      last = error;
      console.log(`Browser not ready (try ${attempt}): ${error.message}`);
    }
  }
  throw new Error(`could not start the browser: ${last.message}`);
}

// Runs in the page. `kind` is click or type.
const FIND = `
const [kind, want] = arguments;
if (typeof want === 'object') return document.querySelector(want.css);
const shown = (el) => el.getClientRects().length > 0 && getComputedStyle(el).visibility !== 'hidden';
const clean = (s) => (s || '').replace(/\\s+/g, ' ').trim().toLowerCase();
const goal = clean(want);
const pick = (list, words) =>
  list.find((el) => shown(el) && words(el).some((w) => clean(w) === goal)) ||
  list.find((el) => shown(el) && words(el).some((w) => clean(w).includes(goal)));
if (kind === 'type') {
  const fields = [...document.querySelectorAll('input, textarea, select, [contenteditable=true]')];
  return pick(fields, (el) => [el.getAttribute('aria-label'), el.placeholder, el.name,
    ...[...(el.labels || [])].map((l) => l.innerText)]) || null;
}
const controls = [...document.querySelectorAll('button, a, summary, label, input[type=submit], input[type=button], [role=button], [role=link], [role=tab], [role=menuitem]')];
return pick(controls, (el) => [el.innerText, el.value, el.getAttribute('aria-label'), el.title]) ||
  pick([...document.body.querySelectorAll('*')].reverse(), (el) => [el.innerText]) || null;
`;

// Safari on a simulator drops some WebDriver presses (the keyboard moves the page under them), so
// there the page presses its own element. Something lying over it still counts as a failure.
const PRESS = `
const el = arguments[0];
el.scrollIntoView({ block: 'center', inline: 'center' });
const box = el.getBoundingClientRect();
const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
if (hit && hit !== el && !el.contains(hit) && !hit.contains(el)) return 'covered by ' + hit.tagName.toLowerCase() + (hit.id ? '#' + hit.id : '');
el.click();
return '';
`;

const VALUE = `const el = arguments[0]; return el.isContentEditable ? el.innerText : el.value;`;

// The native setter, so a page built with a framework sees the change as typing.
const FILL = `
const [el, text] = arguments;
el.focus();
if (el.isContentEditable) el.textContent = text;
else Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), 'value').set.call(el, text);
el.dispatchEvent(new Event('input', { bubbles: true }));
el.dispatchEvent(new Event('change', { bubbles: true }));
`;

const ENTER = `
const el = document.activeElement;
const key = { key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true, cancelable: true };
if (el.dispatchEvent(new KeyboardEvent('keydown', key)) && el.form && el.tagName === 'INPUT') el.form.requestSubmit();
el.dispatchEvent(new KeyboardEvent('keyup', key));
`;

const WATCH_ERRORS = `
if (window.__deviceRunErrors) return;
const seen = (window.__deviceRunErrors = []);
addEventListener('error', (e) => seen.push(String(e.message || e.type)));
addEventListener('unhandledrejection', (e) => seen.push('unhandled: ' + String(e.reason)));
const say = console.error.bind(console);
console.error = (...a) => { seen.push(a.map(String).join(' ')); say(...a); };
`;

async function until(what, look) {
  const end = Date.now() + WAIT_MS;
  for (;;) {
    let found = null;
    try {
      found = await look();
    } catch (error) {
      if (Date.now() > end) throw error;
    }
    if (found) return found;
    if (Date.now() > end) throw new Error(`${what} within ${WAIT_MS / 1000} seconds`);
    await sleep(300);
  }
}

const seen = (text) => script('return !!document.body && document.body.innerText.includes(arguments[0])', text);
const label = (target) => (typeof target === 'object' ? target.css : `"${target}"`);
const find = (kind, target) => until(`no ${label(target)} to ${kind}`, async () => (await script(FIND, kind, target))?.[ELEMENT]);

function fileName(name) {
  const plain = String(name).replace(/[^A-Za-z0-9_-]+/g, '-').slice(0, 40) || 'picture';
  return `${String(report.pictures.length + 1).padStart(2, '0')}-${plain}.png`;
}

/** The page as the browser drew it. */
async function shot(name) {
  const file = fileName(name);
  writeFileSync(join(out, file), Buffer.from(await inSession('GET', '/screenshot'), 'base64'));
  report.pictures.push(file);
}

/** The whole device screen, so a native app or the keyboard is in the picture. */
function screen(name) {
  const file = fileName(name);
  const path = join(out, file);
  if (udid) must('xcrun', ['simctl', 'io', udid, 'screenshot', path]);
  else if (platform === 'windows') {
    const quoted = path.replace(/'/g, "''");
    must('powershell', ['-NoProfile', '-Command', `Add-Type -AssemblyName System.Windows.Forms,System.Drawing;
$a=[System.Windows.Forms.SystemInformation]::VirtualScreen;
$b=New-Object System.Drawing.Bitmap $a.Width,$a.Height;
[System.Drawing.Graphics]::FromImage($b).CopyFromScreen($a.Location,[System.Drawing.Point]::Empty,$a.Size);
$b.Save('${quoted}')`]);
  } else throw new Error('"screen" works on iphone, ipad and windows');
  report.pictures.push(file);
}

async function step(one) {
  if ('open' in one) {
    await until(`${one.open} did not load`, async () => {
      await inSession('POST', '/url', { url: one.open });
      // A browser's own error page has loaded too, so a refused connection is looked for by name.
      return script("return !/^(chrome-error|about:neterror)/.test(location.href) && !/ERR_CONNECTION_REFUSED|Safari (can’t|cannot) (open|connect)/i.test(document.body ? document.body.innerText : '')");
    });
    await script(WATCH_ERRORS);
  } else if ('see' in one) await until(`did not see "${one.see}"`, () => seen(one.see));
  else if ('gone' in one) await until(`"${one.gone}" was still there`, async () => !(await seen(one.gone)));
  else if ('click' in one) {
    const target = await find('click', one.click);
    if (udid) {
      const why = await script(PRESS, { [ELEMENT]: target });
      if (why) throw new Error(`${label(one.click)} is ${why}`);
    } else await inSession('POST', `/element/${target}/click`, {});
    await sleep(500);
    await script(WATCH_ERRORS);
  } else if ('type' in one) {
    const field = await find('type', one.into);
    await inSession('POST', `/element/${field}/clear`, {}).catch(() => {});
    await inSession('POST', `/element/${field}/value`, { text: one.type }).catch(() => {});
    // A field that did not take the keys is filled by script.
    if ((await script(VALUE, { [ELEMENT]: field })) !== one.type) await script(FILL, { [ELEMENT]: field }, one.type);
  } else if ('press' in one) {
    const keys = { Enter: '\uE007', Tab: '\uE004', Escape: '\uE00C' };
    if (!keys[one.press]) throw new Error(`press is one of ${Object.keys(keys).join(', ')}`);
    if (udid && one.press === 'Enter') return script(ENTER);
    const active = await inSession('GET', '/element/active');
    await inSession('POST', `/element/${active[ELEMENT]}/value`, { text: keys[one.press] });
  } else if ('wait' in one) await sleep(Math.min(Number(one.wait) || 0, 60) * 1000);
  else if ('shot' in one) await shot(one.shot);
  else if ('screen' in one) {
    await sleep(1500); // Let the window finish drawing.
    screen(one.screen);
  }
  else if ('install' in one) {
    if (!udid) throw new Error('"install" puts an .app on an iPhone or iPad simulator; on Windows use "run" or "serve"');
    must('xcrun', ['simctl', 'install', udid, resolve(one.install)]);
    if (one.launch) must('xcrun', ['simctl', 'launch', udid, one.launch]);
  }
}

async function collectErrors() {
  if (!session) return;
  const errors = await script('return (window.__deviceRunErrors || []).splice(0)').catch(() => []);
  report.page_errors.push(...errors.map((e) => e.slice(0, 500)).slice(0, 50));
}

function summary() {
  const lines = [`## ${platform}: ${report.ok ? 'passed' : 'failed'}`, ''];
  if (report.device) lines.push(report.device, '');
  if (report.browser) lines.push(report.browser, '');
  if (report.error) lines.push(`**${report.error}**`, '');
  for (const s of report.steps) lines.push(`- ${s.ok ? 'ok' : 'FAILED'} \`${s.step}\`${s.error ? `: ${s.error}` : ''}`);
  if (report.page_errors.length) lines.push('', 'Errors in the page:', ...report.page_errors.map((e) => `- ${e}`));
  return `${lines.join('\n')}\n`;
}

async function main() {
  mkdirSync(out, { recursive: true });
  try {
    if (!ON.includes(platform)) throw new Error(`DEVICE_RUN_ON is one of ${ON.join(', ')}`);
    const request = parseRequest(readFileSync(requestPath, 'utf8'));
    if (request.run) await runCommand(request);
    if (request.serve) start(...shellArgs(request.shell, request.serve), 'serve.log');
    // A command on its own needs no browser. A simulator is still booted for `install`.
    if (request.steps.length) await openSession(platform);
    for (const one of request.steps) {
      const entry = { step: JSON.stringify(one).slice(0, 200), ok: true };
      const from = Date.now();
      report.steps.push(entry);
      try {
        await step(one);
      } catch (error) {
        entry.ok = false;
        entry.error = error.message.slice(0, 500);
        throw new Error(`step ${report.steps.length} failed: ${entry.error}`);
      } finally {
        entry.ms = Date.now() - from;
        await collectErrors();
      }
    }
  } catch (error) {
    report.ok = false;
    report.error = error.message;
    console.error(error.message);
    // An annotation, so the reason is on the run's page and in the API, not only in the log.
    if (process.env.GITHUB_ACTIONS) console.log(`::error title=Device run (${platform})::${error.message.replace(/%/g, '%25').replace(/\r?\n/g, '%0A')}`);
    if (session) {
      await shot('failure').catch(() => {});
      report.page_text = await script('return document.body.innerText.slice(0, 1500)').catch(() => '');
    }
  } finally {
    if (session) await driver('DELETE', `/session/${session}`).catch(() => {});
    stopChildren();
    writeFileSync(join(out, 'report.json'), `${JSON.stringify(report, null, 2)}\n`);
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, summary());
    console.log(summary());
  }
  process.exit(report.ok ? 0 : 1);
}

if (process.env.DEVICE_RUN_ON !== undefined) await main();
