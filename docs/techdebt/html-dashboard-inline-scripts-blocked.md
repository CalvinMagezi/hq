# An agent-made HTML dashboard's inline scripts do not run in the web app

**Reason skipped:** the fix is a second document with its own policy (a route or static page the
frame loads), which is more than the change that made fenced HTML render.
**Date:** 2026-12-03
**Where:** `apps/hq-web/src/components/HtmlDashboardView.tsx`, `crates/hq-web/src/security_headers.rs`
**Decision (2026-12-03):** dashboards stay static HTML and CSS for now; charts come from the drawn-chart export. The script frame is not being built.
**Remove when:** a dashboard frame loads from a document that carries its own policy, or the
decision is made that dashboards are static HTML and CSS only (then delete this file and keep the
`office_create` wording).

The frame is `srcdoc`, and a `srcdoc` document inherits the page's Content-Security-Policy. The app's
policy has `script-src 'self'` plus hashes of its own shell scripts, so a dashboard's inline `<script>`
is refused (checked in Chromium with the same policy: markup and style render, the script does not
run). Static HTML, CSS and inline SVG draw fine. A chart that needs JavaScript stays blank, and a
chart library from a CDN is blocked on purpose (no outside network).

The frame document now also carries its own no-network policy (`frameDocument`), so the privacy rule
holds wherever the app's policy is not the one inherited. It cannot loosen the app's policy.

Fix, if scripts are wanted: serve the frame from `/html-frame.html` (a static page) with a header
exception of `script-src 'unsafe-inline'; default-src 'none'`, `sandbox allow-scripts`, and hand it
the HTML through `postMessage` from the parent. Check the desktop proxy (`hq-desktop`), which adds a
policy of its own.
