import { copyFileSync, existsSync } from "node:fs"
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

export default defineConfig({
  base: '/',
  plugins: [
    react(),
    {
      name: 'copy-og-image',
      // Social scrapers (Discord, Telegram, X, WhatsApp, iMessage) fetch the OG image as a
      // plain file. The API only serves real files from /assets, so the thumbnail is copied
      // there — a stable, un-fingerprinted URL the meta tags in index.html can rely on.
      closeBundle() {
        for (const f of ['og.jpg']) {
          const src = `${process.cwd()}/public/${f}`
          const dest = `${process.cwd()}/dist/assets/${f}`
          if (existsSync(src)) copyFileSync(src, dest)
        }
      },
    },
  ],
  // noVNC uses top-level await, so the bundle target has to be ES2022 or newer.
  esbuild: { target: 'es2022' },
  // Vite's dependency scanner has its own esbuild target; keep it aligned with the production
  // transform so `npm run dev` can pre-bundle noVNC as well.
  optimizeDeps: {
    esbuildOptions: { target: 'es2022' },
  },
  build: {
    target: 'es2022',
    outDir: 'dist',
    sourcemap: false,
    chunkSizeWarningLimit: 700,
    rollupOptions: {
      output: {
        // recharts is only used on the monitoring charts: give it its own chunk so
        // app-logic releases do not invalidate the (large) chart code cache.
        manualChunks(id: string) {
          // Isolate the shared runtime first. Otherwise Rollup moves React into
          // the charts chunk and the login screen must preload the entire library.
          if (/node_modules\/(react|react-dom|scheduler)\//.test(id)) return 'react'
          if (id.includes('node_modules/recharts') || id.includes('node_modules/d3-')) return 'charts'
        },
      },
    },
  },
})
