# mtw-web（前端）

`music-tag-web` 的 Rust 后端重写版的前端。**契约唯一来源是 `../docs/api.md`**，
类型映射在 `src/api/types.ts`（与 §2 一一对应）。

技术栈：Vue 3.5 + Vite + TypeScript + Tailwind CSS v4 + reka-ui + TanStack Query + Vue Router。

## 开发

```bash
pnpm install
pnpm dev            # http://localhost:5173，/api 反代到 127.0.0.1:8080
MTW_BACKEND=http://127.0.0.1:18080 pnpm dev   # 后端在别的端口时
pnpm typecheck      # vue-tsc --noEmit
pnpm test           # vitest（标签三态 patch 的差分逻辑）
pnpm build          # 产物在 dist/，交给宿主机 nginx 托管
```

后端（见 `../rust/README.md`）：

```bash
cd ../rust && MTW_LIBRARY_ROOT=/path/to/music MTW_DATA_DIR=/var/lib/mtw ./target/release/mtw
```

## 部署

前端是**纯静态站点**，没有 SSR、不需要 Node 运行时。nginx 配置放在宿主机
（`~/nixos-config`），本仓库不携带。

需要满足两点：

1. 静态文件指向本目录的 `dist/`；
2. `/api/` 反代到后端的监听地址（默认 `127.0.0.1:8080`）。**API 与前端同源**，
   因此后端不开 CORS、不开 gzip（`docs/api.md` §0.3、§11-D13）。

浏览器直接刷新 `/jobs/xxx` 这类路由时，需要 SPA 回退：

```nginx
location / {
  root /path/to/music-tag-web/web2/dist;
  try_files $uri /index.html;
}
location /api/ {
  proxy_pass http://127.0.0.1:8080;
  proxy_buffering off;   # SSE（/jobs/{id}/events）必须关掉缓冲
}
```

挂在子路径（如 `/music-tag/`）时改两处：`vite.config.ts` 的 `base`
和 nginx 的 `location`，`src/router` 自动跟随 `import.meta.env.BASE_URL`。

作业进度走 SSE，**不要**在 nginx 打开 `proxy_buffering`，否则进度要等作业结束才刷出来。

## 结构

```
src/
├── api/
│   ├── types.ts       # docs/api.md §2 的 TS 映射
│   ├── client.ts      # fetch 封装 + 错误信封 → ApiError（按 code 分支）
│   ├── endpoints.ts   # 每个端点一个函数
│   └── sse.ts         # /jobs/{id}/events 订阅
├── queries/           # TanStack Query hooks（meta / 目录列表）
├── components/        # DirTree / FileList（虚拟滚动）/ EditPanel / TagForm / AudioPlayer
│                      # CoverPicker / LookupPanel / Modal / Batch·Autotag·TidyDialog
├── views/             # BrowseView / JobsView / RecordsView
└── lib/format.ts      # 字节、时长、时间、相对路径工具
```

## 写入安全

- 表单基于「草稿差分」：**未修改的字段不进 patch**（`null` 在服务端表示清空，不能拿它当"不改"，见 `docs/api.md` D27）。
- 「写入」按钮只有在对**当前这份改动**做过 `dry_run` 预览后才可用；改动一改，预览即失效。
- 重命名冲突返回 409，后端绝不覆盖；成功后 UI 跳到新路径所在目录。
- 有未落盘改动时切换文件/目录会弹确认，`beforeunload` 也会拦刷新。

## 进度

- [x] 脚手架 + 只读视图（`/meta`、`/fs/list`、目录树、虚拟滚动、record 角标）
- [x] 单文件闭环（`GET /tags` → 表单 → `POST /lookup` → `GET /lyric` → `PUT /tags`，强制先 dry_run 预览）
- [x] 封面（`cover: {kind:"upload", id}`，列表/表单都用 URL）
- [x] 批量（多选 → `PUT /tags/batch`；每字段显式「不改/设为/清空」，先 dry_run；>100 自动转作业）
- [x] 作业面板（`GET /jobs`、`GET /jobs/{id}`、失败明细筛选、取消、运行中走 SSE）
- [x] 整理 + 记录页（`POST /tidy` 预览 `moves` 后执行、`GET /records` 含 `missing` 标记）
- [x] 未保存改动保护（切文件/切目录/关标签页都会拦一下）
- [x] 列表封面缩略图（工具栏「封面」开关，默认关：每个文件一次 `/cover` 请求）
- [x] 试听（`GET /stream` + Range；播放/暂停、拖动进度、±秒、音量、键盘空格/←→；不可播容器给提示）
