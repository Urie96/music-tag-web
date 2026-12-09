# Music Tag Web v1

音乐库标签刮削/编辑工具：**Rust 后端 + Vue 3 前端**，单用户自建使用。

这是重写版本，**不包含**上游 Django + Vue2 的历史代码。契约以 [`docs/api.md`](docs/api.md) 为唯一来源。

```
docs/api.md       HTTP 契约（19 个端点、数据模型、错误码、写入规则、决策记录）
rust/             后端：mtw-core（引擎）+ mtw-api（axum，bin 名 mtw）
web/              前端：Vue 3 + Vite + TS + Tailwind + reka-ui + TanStack Query
```

## 能力

- 目录实时浏览（自然排序、虚拟滚动、处理状态角标），不建索引
- 标签读写：flac / mp3 / ape / wav / aiff / wv / m4a / ogg / opus / mpc / dsf / dff
  （ID3 写 v2.4；每个字段只写一个 canonical 键；三态 patch：缺省=不改、`null`/`""`/`[]`=清空）
- 封面：独立 URL + ETag/304 + 缩略图缓存；写入支持上传 / 平台 URL；**不传 base64**
- 在线刮削：网易云 / 咪咕 / 酷狗（文本搜索）+ Acoustid（声学指纹，可选）
- 打分匹配（繁简归一、多歌手、strict/loose 阈值）
- 异步作业：批量写标签 / 批量刮削，SSE 推进度，可取消，失败明细可筛
- 整理文件夹：按 1–3 级标签分组移动，默认 `dry_run` 预览，冲突不覆盖
- 处理记录（SQLite 三张表），文件消失时标 `missing` 而不删数据
- 试听：`GET /stream` 直出原始字节 + `Range` seek，**不转码**（FLAC 开头的非标准 ID3v2 块
  会在直出时跳过，否则 Firefox 放不了；ape/wv/mpc/dsf/dff 浏览器放不了，只给提示）

**有意不做**：Subsonic API、用户/认证（交给前置代理）、MySQL、gzip、Docker、转码、
CUE 切割、歌词翻译、wma/tta。理由见 `docs/api.md` §0.2、§11。

## 本地开发

```bash
# 后端（默认 127.0.0.1:8080）
cd rust && cargo build --release
./target/release/mtw --library-root /path/to/music --data-dir ./data

# 前端（http://localhost:5173，/api 反代到后端）
cd web && pnpm install && pnpm dev

# 校验
cd rust && cargo test                 # 30 单元 + 6 集成
cd web && pnpm typecheck && pnpm test && pnpm build
```

## 部署

前端是**纯静态站点**（源码在 `web/`，`dist/` 不进 git，构建时生成），后端是**单个二进制、无运行时依赖**。
nginx 配置放在宿主机（例如 NixOS 的 `services.nginx`），本仓库不携带。

### 0. 构建前端产物

```bash
cd web && pnpm install --frozen-lockfile && pnpm build   # 产物: web/dist
```

在 nix 里打包时把 `web/` 作为 `src`，执行同样的两步，取 `dist` 安装到 `$out`；
`node_modules` 用 `pnpm.fetchDeps`（或固定的 FOD）准备，构建阶段不要联网。

### 1. 后端

```bash
./rust/target/release/mtw \
  --library-root /media/music \
  --data-dir /var/lib/mtw \
  --bind 127.0.0.1:8080 \
  --root-label 曲库
```

systemd（或 NixOS 里等价的 `systemd.services`）：

```ini
[Service]
ExecStart=/srv/music-tag-web/rust/target/release/mtw \
  --library-root /media/music --data-dir /var/lib/mtw \
  --bind 127.0.0.1:8080 --root-label 曲库
User=mtw
Group=mtw
Restart=on-failure
# 可选：声学指纹识别
# Environment=MTW_FPCALC=/run/current-system/sw/bin/fpcalc
```

**后端不做鉴权**，只监听 `127.0.0.1` 或 unix socket，由 nginx 转发并负责认证。

### 2. nginx

```nginx
location /api/ {
    proxy_pass http://127.0.0.1:8080;
    proxy_http_version 1.1;
    proxy_buffering off;        # 作业进度走 SSE，缓冲会把进度憋到结束才出
    proxy_read_timeout 1h;      # 批量刮削可能跑很久
    client_max_body_size 21m;   # POST /covers 上限 20 MiB
}

location / {
    root /srv/music-tag-web/dist;    # 前端构建产物
    try_files $uri /index.html;      # /jobs、/records 是前端路由
}

location /assets/ {
    root /srv/music-tag-web/dist;
    expires 1y;
    add_header Cache-Control "public, immutable";
}
```

前端与 API **同源**，所以后端不开 CORS、不开 gzip（`docs/api.md` §0.3、D13）。
试听用的 `Range` 请求 nginx 默认透传；上面 `/api/` 的 `proxy_buffering off` 对 SSE 与音频流都有利。

### 3. 可选依赖

| 依赖 | 用途 | 缺失时 |
|---|---|---|
| `fpcalc`（chromaprint） | 声学指纹识别 | `/meta` 的 `features.fingerprint=false`，前端隐藏指纹按钮 |

```bash
nix shell nixpkgs#chromaprint -c ./rust/target/release/mtw --library-root /media/music
```

## 数据

`<data-dir>/mtw.db`（SQLite，WAL）存三张表：`record`（每文件最近结果）、`job`、`job_item`；
`<data-dir>/covers/` 是上传封面暂存（TTL 1 小时），`<data-dir>/cache/thumb/` 是缩略图缓存。
删掉 `mtw.db` 只丢历史和角标，**不影响曲库文件**。

进程重启时上次 `queued`/`running` 的作业会被标记为 `failed`（作业队列不跨重启，见 D23）。

## 安全边界

- 所有 API 路径都相对 `--library-root`，响应里**不出现宿主机绝对路径**（`..`、符号链接逃逸一律 400）。
- 重命名/整理**绝不覆盖**已有文件；整理默认 `dry_run`，先看 `moves` 再执行。
- 无鉴权、无多用户：只部署在可信网络里，前面必须有反向代理。

## License

GPL-3.0（沿用上游），见 [`LICENSE`](LICENSE)。
