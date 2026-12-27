// Opens Chromium with the HQ extension loaded and leaves it open for `tests/browser_live.rs`.
// Usage: node browser_live.cjs <extension dir> <user data dir> <first url>
const { chromium } = require("playwright");

const [extension, profile, url] = process.argv.slice(2);

(async () => {
  const context = await chromium.launchPersistentContext(profile, {
    channel: "chromium",
    args: [`--disable-extensions-except=${extension}`, `--load-extension=${extension}`],
  });
  // Left open, as for a person who is away: Playwright would otherwise dismiss every message box.
  context.on("dialog", () => {});
  const page = context.pages()[0] ?? (await context.newPage());
  await page.goto(url);
  process.stdout.write("ready\n");
  // The test closes stdin when it is done.
  process.stdin.on("end", async () => {
    await context.close();
    process.exit(0);
  });
  process.stdin.resume();
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
