// A picture of the page, for the Chromium lane, with the logins covered.
//
// The text of a page is scrubbed of the login's values on its way out. A picture cannot be, so
// whatever shows a value is painted over before it is taken: password boxes, fields that hold a
// value and the smallest element whose text does. The page is looked at again afterwards, and a
// picture during which the page drew a value somewhere new is thrown away. What a page draws itself
// (a canvas, a picture, a stylesheet's own words, a closed shadow root) is not read here.
'use strict';

const MARK = 'data-hq-covered';
// A shorter value would cover half the page, and is no login.
const SHORTEST = 3;
// A reply travels as one line, and the host reads at most 1 MiB of one.
const MAX_BYTES = 600 * 1024;
// One paint colour, so a reader knows what is covered and what is the page.
const PAINT = '#7a7a7a';

// Runs in the page. Marks what shows one of `values` and says how many were newly marked.
function cover({ values, mark }) {
  const flat = (t) => String(t || '').replace(/[\s\u200b-\u200d\u2060\ufeff]/g, '').toLowerCase();
  const wanted = values.map(flat).filter(Boolean);
  const shows = (t) => {
    const f = flat(t);
    return wanted.some((v) => f.includes(v));
  };
  let fresh = 0;
  const put = (el) => {
    if (!el.hasAttribute(mark)) {
      el.setAttribute(mark, '');
      fresh += 1;
    }
  };
  const visit = (root) => {
    for (const el of root.querySelectorAll('*')) {
      if (el.shadowRoot) visit(el.shadowRoot);
      const tag = el.localName;
      if (tag === 'script' || tag === 'style' || tag === 'head' || tag === 'title' || tag === 'meta') continue;
      if (tag === 'input' || tag === 'textarea' || tag === 'select') {
        const chosen = tag === 'select' ? [...el.selectedOptions].map((o) => o.textContent).join(' ') : '';
        if (el.type === 'password' || shows(el.value) || shows(el.placeholder) || shows(chosen)) put(el);
        continue;
      }
      if (el.getAttribute('alt') && shows(el.getAttribute('alt'))) put(el);
      // The deepest element whose text holds it, which also finds a value split across spans.
      if (shows(el.textContent) && ![...el.children].some((c) => shows(c.textContent))) put(el);
    }
  };
  visit(document);
  return fresh;
}

async function coverAll(page, values, Refusal) {
  let fresh = 0;
  for (const frame of page.frames()) {
    try {
      fresh += await frame.evaluate(cover, { values, mark: MARK });
    } catch {
      // A frame that cannot be looked into could show anything.
      if (!frame.isDetached()) throw new Refusal('cannot_cover', 'part of this page cannot be checked for the login, so no picture was taken: try again');
    }
  }
  return fresh;
}

// `element`: scrolled into view first. `secrets`: the values to cover.
async function takePicture(page, { element, secrets, Refusal }) {
  const values = secrets.filter((v) => typeof v === 'string' && v.length >= SHORTEST);
  if (element) await element.scrollIntoViewIfNeeded({ timeout: 10000 });
  for (let attempt = 0; attempt < 3; attempt += 1) {
    await coverAll(page, values, Refusal);
    const covered = page.frames().map((f) => f.locator('[' + MARK + ']'));
    let bytes;
    for (const quality of [70, 40, 20]) {
      bytes = await page.screenshot({ type: 'jpeg', quality, scale: 'css', mask: covered, maskColor: PAINT, timeout: 15000 });
      if (bytes.length <= MAX_BYTES) break;
    }
    if (bytes.length > MAX_BYTES) throw new Refusal('too_large', 'the picture of this page is too large to send');
    // Anything that began to show a value while the picture was taken may be in it uncovered.
    if ((await coverAll(page, values, Refusal)) === 0) {
      let count = 0;
      for (const loc of covered) count += await loc.count().catch(() => 0);
      const size = page.viewportSize();
      return { data: bytes.toString('base64'), width: size.width, height: size.height, covered: count };
    }
  }
  throw new Refusal('page_moving', 'the page keeps redrawing the login, so no picture was taken: wait, then try again');
}

module.exports = { takePicture };
