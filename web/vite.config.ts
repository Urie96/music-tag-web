import { fileURLToPath, URL } from 'node:url'

import vue from '@vitejs/plugin-vue'
import tailwindcss from '@tailwindcss/vite'
import { defineConfig } from 'vite'

const BACKEND = process.env.MTW_BACKEND ?? 'http://127.0.0.1:8080'

export default defineConfig({
  plugins: [vue(), tailwindcss()],
  resolve: {
    alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) },
  },
  // 生产构建交给宿主机 nginx 直接托管 dist/，API 与前端同源。
  // 若 nginx 把站点挂在子路径下，把 base 改成 '/子路径/'（路由 base 同值）。
  base: '/',
  server: {
    port: 5173,
    // dev 期间把 /api 转发给本地 mtw，SSE 也能直通
    proxy: {
      '/api': { target: BACKEND, changeOrigin: false },
    },
  },
  build: { outDir: 'dist', sourcemap: false },
})
