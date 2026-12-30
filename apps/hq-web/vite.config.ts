import { defineConfig } from 'vite'
import { tanstackStart } from '@tanstack/react-start/plugin/vite'
import viteReact from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import { oldWebViewCss } from './scripts/old-webview-css'
import path from 'node:path'
import fs from 'node:fs'
import pkg from './package.json'

const certDir = path.resolve(__dirname, 'certs')
const tlsHost = process.env.TLS_HOST ?? ''
const certPath = tlsHost ? path.join(certDir, `${tlsHost}.crt`) : ''
const httpsConfig = certPath && fs.existsSync(certPath)
  ? {
      key: fs.readFileSync(path.join(certDir, `${tlsHost}.key`)),
      cert: fs.readFileSync(certPath),
    }
  : undefined

export default defineConfig({
  define: { __APP_VERSION__: JSON.stringify(process.env.HQ_WEB_VERSION ?? pkg.version) },
  css: { postcss: { plugins: [oldWebViewCss()] } },
  server: {
    port: 4747,
    strictPort: true,
    host: '0.0.0.0',
    allowedHosts: true,
    https: httpsConfig,
    proxy: {
      '/api': {
        target: 'http://localhost:5678',
      },
      '/ws': {
        target: 'http://localhost:5678',
        ws: true,
      },
    },
  },
  build: {
    rollupOptions: {
      // The app's first screen is about forty small files (an icon is one) that load over six connections,
      // each one a round trip when HQ is reached through a phone. Chunks under this size are folded into a neighbour.
      output: { experimentalMinChunkSize: 40_000 },
    },
  },
  resolve: {
    alias: {
      '~': path.resolve(__dirname, 'src'),
    },
  },
  plugins: [
    // Static SPA: the build emits dist/client/index.html, which Rust hq-web serves for every client route.
    tanstackStart({ spa: { enabled: true, prerender: { outputPath: '/index' } } }),
    viteReact(),
    tailwindcss(),
  ],
})
