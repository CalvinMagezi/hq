// Writes a brotli copy (`file.br`) beside the files the first screen loads, after the build.
// The Rust server sends a `.br` file as is to a browser that takes brotli (tower-http `precompressed_br`),
// so nothing is compressed per request. That matters most on the phone, which serves the window: its own
// compressing spent CPU on every cold start, at a lower setting than this, so the file was bigger too.
//
// Only what index.html references, plus sw.js: the lazy chunks (language grammars, other pages) stay as
// they are and are compressed on demand, which keeps the Android app's bundled copy from growing.
import { brotliCompressSync, constants } from 'node:zlib'
import { readFileSync, writeFileSync, existsSync } from 'node:fs'
import { join } from 'node:path'

const dist = process.argv[2] ?? 'dist/client'
const html = readFileSync(join(dist, 'index.html'), 'utf8')
const files = new Set(html.match(/\/assets\/[\w.\-]+\.(?:js|css|mjs)/g) ?? [])
if (existsSync(join(dist, 'sw.js'))) files.add('/sw.js')

let before = 0
let after = 0
for (const url of files) {
  const path = join(dist, url)
  if (!existsSync(path)) continue
  const raw = readFileSync(path)
  const packed = brotliCompressSync(raw, {
    params: { [constants.BROTLI_PARAM_QUALITY]: 11, [constants.BROTLI_PARAM_SIZE_HINT]: raw.length },
  })
  // A file that barely shrinks is not worth a second copy.
  if (packed.length > raw.length * 0.9) continue
  writeFileSync(`${path}.br`, packed)
  before += raw.length
  after += packed.length
}
console.log(`precompress: ${files.size} files, ${(before / 1024).toFixed(0)} KB -> ${(after / 1024).toFixed(0)} KB brotli`)
