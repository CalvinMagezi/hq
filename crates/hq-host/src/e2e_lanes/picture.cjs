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

// Runs in the page: every element there is, open shadow roots included.
function everything() {
  const found = [];
  const visit = (root) => {
    for (const el of root.querySelectorAll('*')) {
      found.push(el);
      if (el.shadowRoot) visit(el.shadowRoot);
    }
  };
  visit(document);
  return found;
}

// Runs in the page: what each element shows. Its own text and the places of its children, in order.
function contents(elements) {
  const place = new Map(elements.map((el, i) => [el, i]));
  return elements.map((el) => {
    const tag = el.localName;
    const hidden = tag === 'script' || tag === 'style' || tag === 'head' || tag === 'title' || tag === 'meta';
    const parts = [];
    if (!hidden) {
      for (const node of el.childNodes) {
        if (node.nodeType === 3) parts.push(node.nodeValue);
        else if (place.has(node)) parts.push(place.get(node));
      }
    }
    const field = tag === 'input' || tag === 'textarea' || tag === 'select';
    const values = field ? [el.value, el.placeholder, ...(tag === 'select' ? [...el.selectedOptions].map((o) => o.textContent) : [])] : [el.getAttribute('alt')];
    return { field, password: el.type === 'password', values, parts };
  });
}

// Runs here, not in the page: the login's values are never handed to a script world a page shares.
// Says which elements show one.
function showing(seen, values) {
  const flat = (t) => String(t || '').replace(/[\s\u200b-\u200d\u2060\ufeff]/g, '').toLowerCase();
  const wanted = values.map(flat).filter(Boolean);
  const shows = (t) => {
    const f = flat(t);
    return wanted.some((v) => f.includes(v));
  };
  const text = new Array(seen.length).fill('');
  const holds = new Array(seen.length).fill(false);
  const marked = [];
  // Children come after their parents, so from the end each child is read before its parent.
  for (let i = seen.length - 1; i >= 0; i -= 1) {
    const { field, password, values: own, parts } = seen[i];
    text[i] = parts.map((p) => (typeof p === 'string' ? p : text[p])).join('');
    holds[i] = shows(text[i]);
    const inside = parts.some((p) => typeof p === 'number' && holds[p]);
    // The deepest element whose text holds it, which also finds a value split across spans.
    if (field ? password || own.some(shows) : own.some(shows) || (holds[i] && !inside)) marked.push(i);
  }
  return marked;
}

// Marks what shows a value in every frame, and says how many were newly marked.
async function coverAll(page, values, Refusal) {
  let fresh = 0;
  for (const frame of page.frames()) {
    try {
      const elements = await frame.evaluateHandle(everything);
      const marked = showing(await elements.evaluate(contents), values);
      fresh += await elements.evaluate((all, { places, mark }) => {
        let count = 0;
        for (const i of places) {
          if (!all[i].hasAttribute(mark)) {
            all[i].setAttribute(mark, '');
            count += 1;
          }
        }
        return count;
      }, { places: marked, mark: MARK });
      await elements.dispose();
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
      // A real phone's screen is its own: the driver was not told a size.
      const size = page.viewportSize() || await page.evaluate(() => ({ width: Math.round(innerWidth), height: Math.round(innerHeight) }));
      return { data: bytes.toString('base64'), width: size.width, height: size.height, covered: count };
    }
  }
  throw new Refusal('page_moving', 'the page keeps redrawing the login, so no picture was taken: wait, then try again');
}

module.exports = { takePicture };
