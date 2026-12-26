// Bundles the pages' scripts (the control page, the Terminals page and the talk window) and copies their
// static files into ui/dist, which is what tauri.conf.json serves. No framework and no remote
// asset: they all run under `script-src 'self'`.
import { cp, mkdir, rm } from 'node:fs/promises'

await rm('ui/dist', { recursive: true, force: true })
await mkdir('ui/dist', { recursive: true })
const built = await Bun.build({
  entrypoints: ['ui/src/main.ts', 'ui/src/terminals.ts', 'ui/src/talk.ts'],
  outdir: 'ui/dist',
  target: 'browser',
  minify: true,
})
if (!built.success) {
  for (const log of built.logs) console.error(log)
  process.exit(1)
}
await cp('ui/index.html', 'ui/dist/index.html')
await cp('ui/style.css', 'ui/dist/style.css')
await cp('ui/terminals.html', 'ui/dist/terminals.html')
await cp('ui/terminals.css', 'ui/dist/terminals.css')
await cp('ui/talk.html', 'ui/dist/talk.html')
await cp('ui/talk.css', 'ui/dist/talk.css')
// xterm.js draws the terminals; its own stylesheet is a static file so no style is injected.
await cp('node_modules/@xterm/xterm/css/xterm.css', 'ui/dist/xterm.css')
// The shared dark styles and the font files they name, from the web app, so they look alike.
await cp('../hq-web/src/styles/aligned-ui.css', 'ui/dist/aligned-ui.css')
await cp('../hq-web/public/fonts', 'ui/dist/fonts', { recursive: true })
// The terminals' own face (JetBrains Mono, OFL) so they look the same on every Mac; the page names no remote font.
await cp('ui/fonts', 'ui/dist/fonts', { recursive: true })
// The HQ mark the stylesheet's `.a-mark` names.
await mkdir('ui/dist/icons', { recursive: true })
await cp('../hq-web/public/icons/hq-icon-192.png', 'ui/dist/icons/hq-icon-192.png')
