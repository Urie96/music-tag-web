# web2/AGENTS.md

本目录是 `music-tag-web` 前端（Vue 3 + Vite + TS）。

## 契约

`../docs/api.md` 是唯一契约来源：字段、错误码、写入语义、决策记录都在那里。
改接口字段时先改文档，再改 `src/api/types.ts`，最后改调用点。
后端在 `../rust/`，`../applications`、`../component`、`../web` 是旧 Django/Vue2 实现，只读参考。

## 命令

`pnpm dev` / `pnpm typecheck` / `pnpm test` / `pnpm build`。dev 时 `/api` 由 Vite 反代到
`MTW_BACKEND`（默认 `http://127.0.0.1:8080`）。

## 约定

- **三态 patch**（§2.3）：字段缺席=不改、`""`/`[]`=清空、有值=设置。表单要把这三种状态如实传出去。
- **写操作先 `dry_run: true`** 预览，用户确认后再落盘；`tidy` 与批量尤其如此（移动/覆盖不可逆）。
- **封面用 URL**（`cover.thumb_url` 直接进 `<img>`），前端不持有 base64。
- **能力表读 `/meta`**：扩展名、音源、限制都不硬编码（§11-D18）。
- **错误按 `error.code` 分支**，不解析 `message`（§1.4）。
- **试听走 `GET /stream`**（原始字节 + `Range`），前端不做解码/转码；可播性用
  `Audio().canPlayType()` 探（不写死白名单），`ape/wv/mpc/dsf/dff` 浏览器放不了，只提示不隐藏文件。
  后端直出 FLAC 时会跳过开头的非标准 ID3v2 块（Firefox 否则会拒绝，§3.19 / D29 / D30）。
- **路径一律相对 `library_root`** 且以 `/` 开头，响应里不会有宿主机绝对路径（§1.2）。

## 本机

- 本机 8080 被占（`mitmproxy`），本地联调时后端用 `MTW_BIND=127.0.0.1:18080`
  并 `MTW_BACKEND=http://127.0.0.1:18080 pnpm dev`。
- Vite 绑定 `[::1]`，`curl localhost:5173` 可用，`curl 127.0.0.1:5173` 会连接失败。
- 无可用浏览器，UI 的验证方式是 `pnpm typecheck` + `pnpm build` + 对 `/api` 走 dev 代理做真实请求。
