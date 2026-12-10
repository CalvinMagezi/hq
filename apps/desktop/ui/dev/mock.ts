// Builds the UI, adds the Terminals page wired to sample data (terminals-mock.ts) and serves ui/dist on
// localhost, so the page can be looked at and screenshotted with no Rust side. Dev only.
import { readFile, writeFile } from 'node:fs/promises'

const PORT = 5180

await import('../../scripts/build-ui.ts')
const built = await Bun.build({ entrypoints: ['ui/dev/terminals-mock.ts'], outdir: 'ui/dist', target: 'browser' })
if (!built.success) {
  for (const log of built.logs) console.error(log)
  process.exit(1)
}
const page = await readFile('ui/terminals.html', 'utf8')
await writeFile('ui/dist/terminals-mock.html', page.replace('terminals.js', 'terminals-mock.js'))
if (process.argv.includes('--build-only')) process.exit(0)
Bun.serve({ port: PORT, hostname: '127.0.0.1', fetch: (req) => new Response(Bun.file(`ui/dist${new URL(req.url).pathname}`)) })
console.log(`http://127.0.0.1:${PORT}/terminals-mock.html`)
