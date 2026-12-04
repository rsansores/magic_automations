/// <reference types="vitest/config" />
import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import { resolve } from 'node:path'

// `vite` serves the demo (index.html: every view, over a made-up invoicing
// app); `vite build` builds the library a host embeds; `BUILD_DEMO=1 vite
// build` builds the demo as static files for GitHub Pages (dist-demo/) —
// it needs no server.
const demo = process.env.BUILD_DEMO === '1'

export default defineConfig(({ command }) => ({
  plugins: [vue()],
  // Served from https://rsansores.github.io/magic_automations/.
  base: demo ? (process.env.DEMO_BASE ?? '/magic_automations/') : undefined,
  build: demo
    ? { outDir: 'dist-demo', emptyOutDir: true }
    : command === 'build'
      ? {
          lib: {
            entry: {
              automations: resolve(import.meta.dirname, 'src/index.ts'),
              core: resolve(import.meta.dirname, 'src/core/index.ts'),
            },
            formats: ['es'],
          },
          rollupOptions: { external: ['vue'] },
        }
      : undefined,
  test: {
    include: ['src/**/*.test.ts'],
    environment: 'node',
  },
}))
