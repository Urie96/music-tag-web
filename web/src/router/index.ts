import { createRouter, createWebHistory } from 'vue-router'

/**
 * 目录用 query 表达（`/?path=/music/周杰伦`），便于分享链接且不需要 catch-all 回退。
 * 子路径部署时把 BASE_URL（Vite base）与之保持一致即可。
 */
const router = createRouter({
  history: createWebHistory(import.meta.env.BASE_URL),
  routes: [
    { path: '/', name: 'browse', component: () => import('@/views/BrowseView.vue') },
    { path: '/jobs', name: 'jobs', component: () => import('@/views/JobsView.vue') },
    { path: '/records', name: 'records', component: () => import('@/views/RecordsView.vue') },
    { path: '/:pathMatch(.*)*', redirect: '/' },
  ],
})

export default router
