import { defineConfig } from 'vite'

// A classic script also works under WKWebView's restricted file origin.
export default defineConfig({
  base: './',
  build: {
    outDir: '../dist',
    emptyOutDir: true,
    target: 'es2021',
    lib: { entry: 'src/main.ts', name: 'TermFerryUI', formats: ['iife'], fileName: () => 'mobile.js', cssFileName: 'mobile' },
  },
})
