// Signing in on a page, for the Chromium lane: finds the form, types the login HQ was given, submits,
// and says how it went. The tester names the login and gets back one word and an address. It never
// sees a value, and a password goes only into a password box.
'use strict';

const STEP_MS = 10000;
const FORM_WAIT_MS = 10000;
const ANSWER_WAIT_MS = 20000;
// A page that still shows its password box this long after the form was sent has said no.
const SETTLED_MS = 6000;
// Tries a lane may lose with one login. A site locks an account after a few.
const MAX_REFUSED = 3;

const PASSWORD = 'input[type="password"]:visible';
const USER = [
  'input[autocomplete~="username" i]:visible',
  'input[type="email"]:visible',
  'input[autocomplete~="email" i]:visible',
  'input[name*="email" i]:not([type="hidden"]):not([type="password"]):visible',
  'input[name*="user" i]:not([type="hidden"]):not([type="password"]):visible',
  'input[id*="email" i]:not([type="hidden"]):not([type="password"]):visible',
  'input[id*="user" i]:not([type="hidden"]):not([type="password"]):visible',
  'input[name*="login" i]:not([type="hidden"]):not([type="password"]):not([type="submit"]):visible',
];
const CODE = [
  'input[autocomplete="one-time-code" i]:visible',
  'input[name*="otp" i]:visible',
  'input[name*="totp" i]:visible',
  'input[name="code" i]:visible',
  'input[id*="otp" i]:visible',
];
const ROBOT_CHECK = [
  'iframe[src*="/recaptcha/"][src*="bframe"]:visible',
  'iframe[src*="hcaptcha.com"]:visible',
  'iframe[src*="challenges.cloudflare.com"]:visible',
];
const ANOTHER_WAY = /google|apple|github|microsoft|facebook|linkedin|sso|forgot|reset|sign ?up|register|create|magic|passkey/i;
const SIGN_IN_WORDS = /^\s*(sign ?in|log ?in|log ?on)\s*$/i;

const refused = new Map();

// A wait of at most `max` ms that also ends with the whole sign-in's time (`ctx.until`).
const left = (ctx, max) => Math.max(1, Math.min(max, ctx.until - Date.now()));

async function first(page, selectors) {
  for (const s of selectors) {
    const loc = page.locator(s).first();
    if (await loc.isVisible().catch(() => false)) return loc;
  }
  return null;
}

// The box for the account name: one that says so, or the text box just before the password.
async function userBox(page) {
  const named = await first(page, USER);
  if (named) return named;
  const before = page.locator('input[type="text"]:visible, input[type="tel"]:visible, input:not([type]):visible');
  return (await page.locator(PASSWORD).count()) > 0 && (await before.count()) === 1 ? before.first() : null;
}

// Types `value` into the one element `loc` names now. The element is held, so a page that moves on
// between the look and the typing gets an error and not the login.
async function type(loc, value, ctx) {
  const el = await loc.elementHandle({ timeout: left(ctx, STEP_MS) });
  const frame = await el.ownerFrame();
  ctx.checkSite(frame ? frame.url() : '');
  const target = await el.evaluate((n) => (n.form ? n.form.action : ''));
  if (typeof target === 'string' && target) ctx.checkTarget(target);
  if (await el.evaluate((n) => n.readOnly || n.disabled)) return;
  await el.fill(value, { timeout: left(ctx, STEP_MS) });
}

// Sends the form `box` is in: its own button when there is one, Enter when there is not.
async function submit(box, ctx) {
  const form = box.locator('xpath=ancestor::form[1]');
  if ((await form.count()) > 0) {
    const buttons = form.locator('button:not([type="button"]):not([type="reset"]):visible, input[type="submit"]:visible');
    for (let i = 0; i < (await buttons.count()); i += 1) {
      const b = buttons.nth(i);
      const words = await b.evaluate((n) => n.innerText || n.value || n.getAttribute('aria-label') || '');
      if (ANOTHER_WAY.test(words)) continue;
      return b.click({ timeout: left(ctx, STEP_MS) });
    }
  }
  return box.press('Enter', { timeout: left(ctx, STEP_MS) });
}

// Waits for a password or an account box, pressing the page's own "Sign in" once if it shows neither.
async function findForm(page, ctx) {
  const { Refusal } = ctx;
  const until = Date.now() + left(ctx, FORM_WAIT_MS);
  let pressed = false;
  for (;;) {
    const passwords = await page.locator(PASSWORD).count();
    if (passwords > 1) {
      throw new Refusal('not_a_sign_in', 'this page asks for more than one password, so it is not a plain sign-in form: open the sign-in page itself');
    }
    if (passwords === 1 || (await userBox(page))) return;
    if (!pressed) {
      for (const role of ['link', 'button']) {
        const b = page.getByRole(role, { name: SIGN_IN_WORDS }).first();
        if (await b.isVisible().catch(() => false)) {
          pressed = true;
          await b.click({ timeout: left(ctx, STEP_MS) }).catch(() => {});
          break;
        }
      }
    }
    if (Date.now() > until) {
      throw new Refusal('no_form', 'there is no sign-in form on this page. It may be signed in already: look at the page, or pass the address of the sign-in page as url');
    }
    await page.waitForTimeout(250);
  }
}

// The connection failed before the site's answer, so nothing is known about the login. It is not
// counted against it.
function unanswered(ctx) {
  return new ctx.Refusal('connection_failed', 'the connection failed while signing in, so it is not known whether the site got the login: look at the page, then try again');
}

// Whether the site now asks for a one-time code. A code box that was already beside the password
// (a second way in) says nothing until the password box has gone.
async function asksCode(page, before) {
  if (!(await first(page, CODE))) return false;
  return !before || (await page.locator(PASSWORD).count()) === 0;
}

// How the site answered: `signed_in`, `needs_code`, `robot_check` or `refused`.
// `before`: a code box was on the page when the password went.
async function answer(page, ctx, before) {
  const sent = Date.now();
  let clear = 0;
  while (Date.now() - sent < ANSWER_WAIT_MS && Date.now() < ctx.until) {
    // The browser's own error page has no password box either.
    if (page.url().startsWith('chrome-error:')) throw unanswered(ctx);
    await page.waitForTimeout(250);
    if (await asksCode(page, before)) return 'needs_code';
    if (await first(page, ROBOT_CHECK)) return 'robot_check';
    const asks = (await page.locator(PASSWORD).count()) > 0;
    // Once is a page being redrawn; three looks in a row is a page that moved on.
    clear = asks ? 0 : clear + 1;
    if (clear >= 3) {
      await page.waitForLoadState('networkidle', { timeout: left(ctx, 5000) }).catch(() => {});
      if (page.url().startsWith('chrome-error:')) throw unanswered(ctx);
      if (await asksCode(page, before)) return 'needs_code';
      if ((await page.locator(PASSWORD).count()) === 0) return 'signed_in';
      clear = 0;
    }
    if (asks && Date.now() - sent > SETTLED_MS) {
      if (ctx.failed()) throw unanswered(ctx);
      const busy = await page.locator('[aria-busy="true"]:visible, button[type="submit"][disabled]:visible').count();
      // On a slow link an answer still on its way is not a no.
      if (busy === 0 && !(ctx.slow() && ctx.waiting())) return 'refused';
    }
  }
  if (ctx.failed()) throw unanswered(ctx);
  if (ctx.slow() || Date.now() >= ctx.until) {
    throw new ctx.Refusal('too_slow', 'the site had not answered the sign-in in time. It may still be taking it: wait, then look before trying again');
  }
  return 'refused';
}

// `ctx`: `checkSite(url)` and `checkTarget(url)` throw when the login is not for that place,
// `Refusal` is the worker's own error, `until` is when the whole sign-in must have answered, and
// `failed()`, `waiting()` and `slow()` say how the connection is doing.
async function signIn(page, name, login, ctx) {
  const lost = refused.get(name) || 0;
  if (lost >= MAX_REFUSED) {
    throw new ctx.Refusal('too_many_tries', 'the site refused this login ' + lost + ' times, so it is not tried again: the owner should check it in HQ, under Settings, Lockbox');
  }
  ctx.checkSite(page.url());
  await findForm(page, ctx);
  ctx.checkSite(page.url());
  const user = await userBox(page);
  if (user) await type(user, login.user, ctx);
  if ((await page.locator(PASSWORD).count()) === 0) {
    // The account first, the password on the next page.
    await submit(user, ctx);
    const wait = left(ctx, ctx.slow() ? ANSWER_WAIT_MS : FORM_WAIT_MS);
    const shown = await page.locator(PASSWORD).first().waitFor({ state: 'visible', timeout: wait }).then(() => true, () => false);
    if (!shown) {
      if (ctx.failed() || page.url().startsWith('chrome-error:')) throw unanswered(ctx);
      if (await first(page, CODE)) return 'needs_code';
      throw new ctx.Refusal('no_password_box', 'the page took the account name and did not ask for a password: look at the page');
    }
  }
  const password = page.locator(PASSWORD).first();
  await type(password, login.pass, ctx);
  const codeBefore = !!(await first(page, CODE));
  ctx.sending();
  await submit(password, ctx);
  const said = await answer(page, ctx, codeBefore);
  if (said === 'refused') refused.set(name, lost + 1);
  if (said === 'signed_in') refused.delete(name);
  return said;
}

module.exports = { signIn };
