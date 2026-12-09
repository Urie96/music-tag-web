# Music Tag Web — HTTP API 契约 v1

> 目标：作为 **Rust 重写版后端** 的施工图。旧 Django 后端（DRF + Celery + Subsonic）不再兼容，
> 所有契约以本文档为准；前端同步重写，因此**不保留**任何"为迁就旧前端 dist"的兼容字段。
>
> 本文档同时是**行为规范**：凡是旧代码里含糊、有 bug 或自相矛盾的地方，都在 §11「决策记录」里
> 明确写成一个决定，并注明改的原因。

---

## 0. 范围（Scope）

### 0.1 保留

| 能力 | 说明 |
|---|---|
| 目录浏览 | 实时 `readdir`，不建索引 |
| 标签读 | 全格式读取 |
| 标签写 | 单条 / 批量，含变量模板、文件重命名；**只写内嵌标签，不写任何旁挂文件**（D32） |
| 删除 | `POST /fs/delete` 删文件（不是删目录、不进回收站，D37） |
| 在线刮削 | 网易云 / 咪咕 / QQ音乐 / 酷狗 + Acoustid 指纹 |
| 智能刮削 | 多源并发 + 打分排序 |
| 歌词 | 拉取、写入（**不翻译**） |
| 整理文件夹 | 按标签分组移动 |
| 处理记录 | 每个文件最近一次结果，用于列表状态角标 |

### 0.2 明确不做

Subsonic API、用户/认证/权限（由反向代理前置）、MySQL、gzip、转码、CUE 切割、繁简批量转换、文本批量替换、歌词翻译、播放统计、曲库索引（`Track/Album/Artist/Genre/Folder/Attachment/Playlist` 全部 8 张表连同 Celery 扫描链路一并删除，已确认只被 Subsonic 使用）、**wma/tta 等 lofty 不支持的容器**（§7.2）。

### 0.3 部署假设（重要）

- 后端**不做鉴权**，视为只接受可信调用方。**必须** 监听 `127.0.0.1:8080` 或 Unix socket，由前置代理转发。
- 前端静态资源由前置代理直接服务，API 与前端**同源**，因此不需要 CORS。
- 不启用响应压缩，JSON 响应通过 `Content-Length` 交付（封面图走浏览器缓存，见 §3.6）。

### 0.4 外部依赖（全部由 Nix 提供，闭环可复现）

| 依赖 | 必需性 | 用途 | 缺失时的行为 |
|---|---|---|---|
| `fpcalc`（chromaprint） | 可选 | 声学指纹 | `/meta` → `features.fingerprint=false`，`/lookup/fingerprint` 返回 503 |

启动参数：`--fpcalc-path`，不给时按 `PATH` 查找。
**不需要 ffmpeg / ffprobe**：标签读写全部由纯 Rust 的 lofty 完成（见 §7）。

---

## 1. 通用约定

### 1.1 Base URL

```
/api/v1
```

版本只在**不兼容**变更时升级；新增字段不升版本。

### 1.2 路径寻址（核心约定）

所有涉及文件的接口都用 `path` 参数，规则统一：

| 形式 | 解释 |
|---|---|
| `/music/周杰伦/稻香.flac` | 以 `/` 开头 → **相对 `library_root`** 的路径 |
| `周杰伦/稻香.flac` | 不以 `/` 开头 → 同样相对 `library_root` |
| 绝对真实路径 | **不接受**。客户端不需要、也不应该知道宿主机挂载点 |

- 后端把 `library_root` + `path` 规范化后得到真实路径，任何 `..`、符号链接逃逸、`\0` 一律 `400 PATH_INVALID`。
- 响应里的 `path`/`from`/`to` 字段一律返回**相对 `library_root` 的形式**（`/` 开头），前端直接回传即可。
- **响应中绝不允许出现宿主机绝对路径**：`/meta` 也不返回 `library_root` 本身，只返回一个可配置的展示名 `root_label`（默认 `"曲库"`）。日志与错误信封里的 `path` 同样用相对形式。
- `library_root` 由启动参数提供：`--library-root /media/music`（或 `MTW_LIBRARY_ROOT`）。
- 路径在 query string 中必须 percent-encode（UTF-8 字节序）。

### 1.3 编码与类型

- 请求/响应均为 `application/json; charset=utf-8`；上传封面为 `multipart/form-data`。
- 时间：RFC3339 UTC，例如 `"2024-05-01T12:00:00Z"`。
- 字节数：整数（byte），字段名以 `_bytes` 结尾。
- 时长：整数毫秒，字段名以 `_ms` 结尾。
- 比特率：整数 kbps，字段名以 `_kbps` 结尾。
- 布尔字段不以 `is_` 开头（`writable`、`has_timestamps`），避免旧代码 `is_save_lyrics_file` 这类冗余。
- **字段形状稳定**：本文档列出的字段恒存在，空数组返回 `[]`、空值返回 `null`，不做省略。客户端不必区分"缺失"与"为空"（D28）。

### 1.4 错误

**成功**：直接返回资源对象，HTTP 2xx。
**失败**：统一的错误信封 + 非 2xx 状态码。

```json
{
  "error": {
    "code": "TAG_WRITE_FAILED",
    "message": "写入标签失败：文件只读",
    "path": "/music/a.flac",
    "details": { "field": "title" }
  }
}
```

- `code` 为**稳定**的机器可读枚举（见 §6），前端按 `code` 分支，不解析 `message`。
- `message` 是人类可读中文，可随时修改。
- 每个响应带 `X-Request-Id`（后端生成或透传），日志同 ID。

### 1.5 分页

列表型接口统一：

```
?page=1&page_size=100        // page 从 1 开始
```

```json
{ "page": 1, "page_size": 100, "total": 1234, "items": [ ... ] }
```

`page_size` 上限 1000，超出按 1000 处理。

### 1.6 幂等与并发

- `PUT`/`POST` 写操作对**同一路径**串行化（后端按 path 加锁），并发同路径请求返回 `409 PATH_BUSY`。
- 所有写接口支持 `dry_run`（见各接口），用于批量前预览，**必须**用于批量 UI 的确认步骤。

### 1.7 请求体上限

默认 `2 MiB`（标签写操作是纯文本）。上传封面单独放宽到 `20 MiB`。超出返回 `413`。

### 1.8 持久化（只有三块状态）

| 状态 | 载体 | 原因 |
|---|---|---|
| `record`（每文件最近结果 + 文件身份） | **SQLite** | 文件列表角标、失败重试依据；按目录前缀过滤 + 每次刮削单行更新；`dev/ino/size/mtime` 用于文件被 `mv` 后认领（D33） |
| `job` + `job_item` | **SQLite** | SSE 重连快照、分页看失败明细、重启不丢历史 |
| 封面暂存 + 缩略图缓存 | **目录里的文件** | 本身就是图片字节，不需要查询 |
| 配置（library_root / 音源开关 / 限速 / allow_ext） | **TOML** | 启动读一次，不接受运行时修改 |

用 **SQLite（`rusqlite` bundled，WAL 模式，单文件 `<data_dir>/mtw.db`）**：

- 不是数据库服务：无端口、无账号、进程内嵌，Nix 下不需要额外外面的 `sqlite` 包（bundled 静态链入）。
- 纯内存 + JSON 快照是可行的替代，但 `record` 需要按目录前缀查询、单行更新，每次刮削全量重写 JSON 会放大写；`job_item` 需要分页/部分读取。
- 不引入 PG/MySQL：无多实例、无并发写竞争需求。
- 规模参考：10 万文件 ≈ 10 万行 record ≈ 30 MB；`prefix` 查询需在 `path` 上建索引。
- 只存元数据，**不存音频内容**；删掉 `mtw.db` 只丢失“哪些文件刮过”和作业历史，不影响曲库文件。
- 实现：`rusqlite`（`bundled` 静态链接，Nix 下无需额外包）+ WAL；位置 `<data_dir>/mtw.db`，可用 `MTW_DB` 覆盖。
- **进程重启时**，上次处于 `queued`/`running` 的作业会被标记为 `failed`（`error.message = "进程重启，作业中断"`），不会永久卡在 running。

三张表（足以支撑全部接口）：

```sql
record(path TEXT PRIMARY KEY, state TEXT, source TEXT, message TEXT, updated_at TEXT,
       dev INTEGER, ino INTEGER, size_bytes INTEGER, mtime_ns INTEGER);
job(id TEXT PRIMARY KEY, kind TEXT, state TEXT, request TEXT, progress TEXT,
    error TEXT, created_at TEXT, started_at TEXT, finished_at TEXT);
job_item(id INTEGER PRIMARY KEY, job_id TEXT, path TEXT, state TEXT, source TEXT,
         score INTEGER, matched TEXT, renamed_to TEXT, message TEXT);
-- INDEX: record(path), record(dev, ino), record(size_bytes, mtime_ns),
--        job_item(job_id, state), job(created_at DESC)
```

---

## 2. 数据模型

### 2.1 `FileEntry`（目录条目）

```jsonc
{
  "name": "稻香.flac",
  "path": "/music/周杰伦/魔杰座/稻香.flac",
  "kind": "file",                      // "file" | "dir"
  "size_bytes": 38219033,
  "mtime": "2024-05-01T12:00:00Z",
  "ext": "flac",                       // 小写，不含点；目录为 null
  "supported": true,                   // 扩展名在 allow_ext 内（见 §7）；false 时只能看，不能改
  "record": {                          // 最近一次处理结果，无记录则 null
    "state": "ok",                     // ok | failed | skipped
    "source": "netease",
    "updated_at": "2024-05-01T12:01:00Z"
  }
}
```

目录条目额外字段：`"kind": "dir"`、`"child_count": 12`、`ext/size_bytes` 可为 `null`、`record` 恒为 `null`。

### 2.2 `Tags`（读出的标签）

```jsonc
{
  "title": "稻香",
  "artist": ["周杰伦"],                // 数组；标签里是 "A/B" 或 "A;B" 都会归一化成数组
  "albumartist": ["周杰伦"],
  "album": "魔杰座",
  "genre": ["Pop"],                    // 数组；ID3/FLAC 均允许多值
  "year": 2008,                        // 整数；解析失败为 null（原始串见 warnings）
  "date": "2008-10-15",                // 可选，原样返回
  "track_number": 1,
  "track_total": 10,
  "disc_number": 1,
  "disc_total": 1,
  "comment": "",
  "lyrics": "[00:00.00]...",           // 纯文本 LRC；无歌词为 null
  "release_type": "album",             // album|ep|single|compilation|live|remix|soundtrack|demo|null
  "language": "中文",                   // 自由文本，建议值见下；null 表示未设置
  "language_detected": true            // language 是否由后端从歌词推断（而非文件里真实存在）
}
```

- `artist`/`albumartist`/`genre` **恒为数组**，无值时为 `[]`。写回时数组 join 的分隔符由 §3.4 决定。
- `language` 建议值：`中文/英文/日文/韩文/纯音乐`，但后端不校验，接受任意 UTF-8 字符串。
- `language_detected: true` 时前端应以"推断值"样式显示（灰字/虚线），避免用户误以为文件里写了。

### 2.3 `TagPatch`（写标签）

**三态语义，全字段统一：**

| 值 | 含义 |
|---|---|
| 字段缺省（JSON 里根本没这个 key） | **保持原值不变** |
| `null` | **清空该字段** |
| `""` / `[]` / 纯空白 | **清空该字段**（从文件里删除对应 tag，不写空值） |
| 非空值 | **设置为该值** |

> 前端构造 patch 时，**未修改的字段要省略**，不要填 `null`（见 D27）。
> 三态里只有「缺省」表示不改；`null` 与 `""`/`[]` 都表示清空。

> 旧代码用 `if each.get("title")` 判断，`""` 等同于"不改"，导致**永远无法清空标签**。v1 用显式三态修掉。

```jsonc
{
  "title": "稻香",
  "artist": ["周杰伦"],
  "albumartist": ["周杰伦"],
  "album": "魔杰座",
  "genre": ["Pop"],
  "year": 2008,
  "date": "2008-10-15",
  "track_number": 1,
  "track_total": 10,
  "disc_number": 1,
  "disc_total": 1,
  "comment": "",
  "lyrics": "[00:00.00]...",
  "release_type": "album",
  "language": "中文"
}
```

- `artist` 也接受字符串（`"A,B"`），后端按 `,`/`;`/`/` 拆分——仅为兼容用户手输，响应恒为数组。
- `release_type` 写入位置：FLAC/Vorbis → `RELEASETYPE`；ID3 → `TXXX:MusicBrainz Album Type`；其他容器不支持则忽略并在响应 `warnings` 里说明。
- `language` 写入位置：FLAC → `LANGUAGE`；ID3 → `TXXX:LANGUAGE`。
- 数字字段（`year`/`track_number`/…）支持传字符串 `"3/12"`，后端拆成 `3` + `12`。

### 2.4 `Cover`（封面引用）

```jsonc
{ "kind": "keep" }                                  // 不改封面
{ "kind": "remove" }                                // 删除封面
{ "kind": "url", "url": "https://.../cover.jpg" }   // 后端下载
{ "kind": "upload", "id": "u_7f3a2b" }              // 来自 POST /covers
```

缺省即 `{"kind":"keep"}`。**不再接受 base64**（原因见 §11-D1）。

### 2.5 `Candidate`（刮削候选）

```jsonc
{
  "source": "netease",
  "source_id": "185809",
  "title": "稻香",
  "artist": ["周杰伦"],
  "album": "魔杰座",
  "albumartist": ["周杰伦"],
  "year": 2008,
  "track_number": 1,
  "duration_ms": 269000,
  "cover_url": "https://p1.music.126.net/...jpg",   // 后端可直接下载的原始 URL
  "cover_thumb_url": "https://p1.music.126.net/...jpg?param=320y320",
  "score": 6,                                        // 仅 mode=smart 时存在
  "has_lyric": true,
  "lyric_id": "185809"                               // 取歌词用的不透明 ID，默认等于 source_id
}
```

`source_id` 是**该平台内部 ID**（展示/去重用）；`lyric_id` 是取歌词时回传给 `/lyric?id=` 的**不透明字符串**，
默认与 `source_id` 相同。咪咕因为歌词只能通过搜索结果里的直链获取，`lyric_id` 是那个 URL 的 base64url 编码 ——
前端**不应解析**它，原样回传即可。`source` 取值见 §3.1。

### 2.6 `Job`（异步作业）

```jsonc
{
  "id": "j_01HXY...",
  "kind": "autotag",                 // autotag | batch_tags | tidy
  "state": "running",                // queued|running|done|failed|canceled
  "created_at": "2024-05-01T12:00:00Z",
  "started_at": "2024-05-01T12:00:01Z",
  "finished_at": null,
  "progress": { "total": 120, "done": 37, "ok": 35, "failed": 2, "skipped": 0 },
  "error": null,                     // 整作业级失败时的错误信封
  "request": { ... }                 // 回显原始请求，便于前端恢复 UI
}
```

`JobItem`（分页取）：

```jsonc
{
  "path": "/music/a.flac",
  "state": "ok",                     // ok|failed|skipped|canceled
  "source": "netease",
  "score": 6,
  "matched": { "title": "稻香", "artist": ["周杰伦"], "album": "魔杰座" },
  "renamed_to": null,
  "message": null
}
```

### 2.7 `Record`（文件处理记录）

```jsonc
{
  "path": "/music/a.flac",
  "state": "ok",                     // ok|failed|skipped
  "source": "netease",
  "message": null,
  "updated_at": "2024-05-01T12:01:00Z"
}
```

以 **path** 为主键（唯一），另存文件身份（`dev`/`ino`/`size_bytes`/`mtime_ns`，见 D33）。
旧代码以 `parent_path + filename` 为键，文件改名后记录变孤儿 —— v1 在重命名时同步更新记录的主键（§11-D8）。

会迁移记录主键的路径（`Store::rename_record`：同一事务里写新行 + 删旧行）：

| 触发 | 位置 |
|---|---|
| `PUT /tags` 按模板改名 | `main.rs` 写标签后 |
| 批量写作业按模板改名 | `jobs.rs` 批量写 |
| 自动刮削作业按模板改名 | `jobs.rs` autotag |
| `POST /tidy` 移动文件（`status:"ok"` 的每个 `move`） | `main.rs` tidy 后 |

顺序固定为「先搬旧行、再写本次结果」，否则搬旧行会用旧内容覆盖刚写入的状态。`dry_run` 不迁移。
应用**外**的改名/移动无法感知，仍按 `missing=true` 提示（D24）。

---

## 3. 接口

### 3.1 `GET /api/v1/meta`

启动时拉一次，用于渲染可用音源、扩展名、限制。

```jsonc
{
  "version": "1.0.0",
  "root_label": "曲库",                          // 展示名，绝不暴露宿主机路径
  "allow_ext": ["flac","mp3","ape","wav","aiff","wv","m4a","ogg","mpc","opus","dsf","dff"],   // 全部可读写，无只读格式
  "cover_thumb_size": 320,
  "sources": [
    { "id": "netease", "name": "网易云音乐", "can_lookup": true, "can_lyric": true },
    { "id": "migu",    "name": "咪咕音乐",   "can_lookup": true, "can_lyric": true },
    { "id": "kugou",   "name": "酷狗音乐",   "can_lookup": true, "can_lyric": true },
    { "id": "smart",   "name": "智能刮削",   "can_lookup": true, "can_lyric": false }
  ],
  "limits": {
    "sync_batch_max": 100,
    "max_page_size": 1000,
    "upload_max_bytes": 20971520,
    "lookup_limit_per_source": 20
  },
  "features": {
    "fingerprint": true           // fpcalc 可用；false 时前端隐藏“指纹识别”音源
  }
}
```

---

### 3.2 `GET /api/v1/fs/list`

列目录。**实时扫描，不缓存、不建索引。**

| 参数 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `path` | str | `/` | 目录路径（§1.2） |
| `sort` | enum | `name` | `name`\|`mtime`\|`size` |
| `order` | enum | `asc` | `asc`\|`desc` |
| `q` | str | null | 文件名包含过滤，大小写不敏感（服务端过滤，便于大目录） |
| `include_unsupported` | bool | `false` | 是否返回不在 `allow_ext` 内的文件（wma/tta、封面图、其它杂文件）；这类项 `supported:false` |
| `recursive` | bool | `false` | **递归平铺**：把子目录里的音频文件铺到一层返回，目录本身不出现（刮削时只关心文件状态，不关心它在哪一层）；`summary.dirs` 变成「扫过的子目录数」 |
| `with_record` | bool | `true` | 是否附带 `record`（其为 false 可省一次查询） |

响应：

```jsonc
{
  "path": "/music/周杰伦/魔杰座",
  "parent": "/music/周杰伦",
  "entries": [ /* FileEntry[]，目录在前，其后按 sort 排序 */ ],
  "summary": { "dirs": 1, "files": 12, "bytes": 458231234 },
  "truncated": false
}
```

规则：
- `sort=name` 使用**自然排序**（数字段按数值比较），且大小写、繁简不做变换（避免旧代码 `encode('gbk')` 排序的不可移植性与 `10 < 9` 问题）。
- 目录恒排在文件之前；排序稳定（同键按 `name` 兜底）。
- 单目录条目数 > 5000 时返回 `truncated: true` 并截断（避免 NAS 上的巨型目录拖死 UI）。
- `recursive=true` 时条目全是 `kind:"file"`，`path` 仍是相对曲库根的完整路径（前端自己截出相对目录显示）；`q` 只匹配**文件名**；`limit` 限制的是整棵子树，超出置 `truncated`。
- `record` 附带时会顺带做一次**认领**：目录里没有记录的条目会按文件身份（D33）去找「旧路径已消失」的记录并把主键改过来 —— 文件被 `mv` 走后角标仍能亮。这是本接口唯一的写操作，幂等；全库兜底用 `POST /records/reconcile`（§3.20）。
- **按刮削状态筛在前端做**（`web/src/lib/fileFilter.ts`），服务端不额外加参数：`record` 本来就在响应里，`ok|failed|skipped` 有记录即匹配，`none` 表示没有 `record`（从没刮过）；目录始终保留。需要跨目录按状态查全局记录时用 `GET /records?state=`（§3.17）。

错误：`404 PATH_NOT_FOUND`、`400 PATH_INVALID`、`403 PATH_NOT_DIR`。

---

### 3.3 `GET /api/v1/tags`

| 参数 | 说明 |
|---|---|
| `path` | 音频文件路径（必填） |

```jsonc
{
  "path": "/music/周杰伦/魔杰座/稻香.flac",
  "filename": "稻香.flac",
  "size_bytes": 38219033,
  "mtime": "2024-05-01T12:00:00Z",
  "audio": {
    "codec": "flac", "container": "flac", "lossless": true,
    "duration_ms": 269000, "bitrate_kbps": 1012,
    "sample_rate": 44100, "bit_depth": 16, "channels": 2
  },
  "tags": { /* Tags, §2.2 */ },
  "cover": {
    "thumb_url": "/api/v1/cover?path=%2Fmusic%2F...%2F%E7%A8%BB%E9%A6%99.flac&size=thumb",
    "full_url":  "/api/v1/cover?path=...&size=full",
    "width": 1400, "height": 1400, "bytes": 1234567, "format": "jpeg", "etag": "\"a1b2c3\""
  },
  "capabilities": {
    "writable": true, "can_write_lyrics": true, "can_write_cover": true,
    "reason": null
  },
  "warnings": []
}
```

- `cover` 为 `null` 表示无内嵌封面。
- `capabilities.writable=false` 时 `reason` 给出原因，`PUT /tags` 必须据此返回 `415`。
  **当前所有 `allow_ext` 内的格式都可写**，此字段为预留（未来若接入只读容器则用它）。
- `warnings` 是**非致命**信息数组，例如 `"year 原始值 \"2008/10\" 无法解析为整数"`、`"release_type 无法写入 APE 容器"`。

错误：`404 PATH_NOT_FOUND`、`415 UNSUPPORTED_FORMAT`。

---

### 3.4 `PUT /api/v1/tags`

单文件写标签。

```jsonc
{
  "path": "/music/a.flac",
  "patch": { /* TagPatch, §2.3 */ },
  "cover": { "kind": "upload", "id": "u_7f3a2b" },
  "rename": false,
  "dry_run": false,
  "strip_id3": true
}
```

| 字段 | 默认 | 说明 |
|---|---|---|
| `patch` | `{}` | 三态语义 |
| `cover` | `{"kind":"keep"}` | §2.4 |
| `rename` | `false` | 是否按 `patch.filename`/模板重命名（见 §4） |
| `dry_run` | `false` | 只校验+返回将要发生的变更，**不落盘、也不写 record**（预览不该让文件变成「已刮削」，模板改名也不搬记录） |
| `strip_id3` | `true` | FLAC 开头的非标准 ID3v2 块：写入时把 Vorbis 缺的字段搬过来，然后剥掉整块（§7.4 规则 7） |

- **空 `patch` 的写入是有效操作**：前端「预览 → 写入」两步在**没有任何字段改动时也可以点**。`dry_run:false` 的空写入仍然会重存标签（FLAC 顺带剥掉非标准 ID3v2 前缀、规整 PADDING，D30/D31），并把 `record` 置为 `ok`（「已刮削」）。这是给「读得出但容器不干净」的文件（如 `She.flac`）准备的入口；`dry_run:true` 依旧不写 record（D35）。

响应 200：

```jsonc
{
  "path": "/music/a.flac",
  "renamed_to": null,
  "written": ["title", "artist", "cover"],
  "cleared": ["comment"],
  "unchanged": ["year"],
  "warnings": []
}
```

`dry_run` 时 `written/cleared` 表示"将会"，并额外返回 `"dry_run": true`。

错误：
- `409 PATH_BUSY` 同路径并发写
- `409 RENAME_CONFLICT` 目标文件名已存在（**绝不覆盖**，§11-D8）
- `415 UNSUPPORTED_FORMAT` 扩展名不在 `allow_ext` 里
- `422 TAG_WRITE_FAILED` 写入失败（磁盘只读、容器不支持该字段、文件损坏等）
- `507 NO_SPACE` 磁盘满

---

### 3.5 `PUT /api/v1/tags/batch`

把同一份 `patch`/`cover` 应用到多个文件（对应旧"批量修改"）。

```jsonc
{
  "paths": ["/music/album/A.flac", "/music/album/B.flac"],
  "patch": { /* TagPatch */ },
  "cover": { "kind": "keep" },
  "rename": false,
  "dry_run": false,
  "recursive": false,           // paths 里的目录是否递归展开
  "on_error": "continue"        // continue | abort
}
```

`paths` 支持**目录**：目录按 `recursive` 展开音频文件（默认只第一层）；展开结果排序去重。
预览（`dry_run: true`）建议配 `?async=never`，这样拿到的是逐文件结果表而不是作业。
`patch` 内部以**原始 JSON** 透传到作业（见 D25），因此「缺省=不改 / null=清空」的语义在异步模式下同样成立。

执行模式由 query 决定：

```
PUT /api/v1/tags/batch?async=auto     # 默认：len(paths) <= limits.sync_batch_max 同步，否则异步
    ?async=never                      # 强制同步，超阈值返回 400 BATCH_TOO_LARGE
    ?async=always                     # 强制异步，返回 202 + Job
```

同步响应 200：

```jsonc
{
  "ok": 2, "failed": 0,
  "results": [
    { "path": "/music/album/A.flac", "ok": true, "renamed_to": null, "warnings": [] },
    { "path": "/music/album/B.flac", "ok": false, "error": { "code": "TAG_WRITE_FAILED", "message": "..." } }
  ]
}
```

异步响应 202：

```jsonc
{ "job": { /* Job, §2.6 */ } }
```

---

### 3.6 `GET /api/v1/cover`

**封面以独立 HTTP 资源交付，不再走 base64。**（§11-D1）

| 参数 | 说明 |
|---|---|
| `path` | 音频文件路径 |
| `size` | `thumb`（默认，取 `limits.cover_thumb_size`，长边等比缩放）\| `full`（原图，不解码不重编码） |
| `v` | 可选，前端缓存击穿用（写入封面后换值） |

响应：
- `200`，`Content-Type: image/jpeg|image/png|image/webp`，`ETag: "<hash>"`，`Cache-Control: private, max-age=86400, immutable`
- `304`（请求带 `If-None-Match` 命中）
- `404 COVER_NOT_FOUND` 无封面

实现要求：
- ETag 由 `(规范化 path, mtime, size_bytes)` 生成；不读图片内容即可判定，命中缓存目录则直接 `sendfile`。
- `size=thumb` 的产物缓存在 `<data_dir>/cache/thumb/<etag>.<ext>`，LRU 上限可配。
- `full` **不得**重编码（用户可能想另存原图）；`thumb` 统一输出 jpeg（除原图为 png 且有 alpha，此时保持 png）。

---

### 3.7 `POST /api/v1/covers`

上传本地图片作为待写入封面。

`multipart/form-data`：`file`（必填）、`format`（`jpeg`\|`png`\|`keep`，默认 `jpeg`）、`max_edge`（默认 2048）。

```jsonc
{
  "id": "u_7f3a2b",
  "url": "/api/v1/covers/u_7f3a2b",
  "width": 1400, "height": 1400, "bytes": 312000, "format": "jpeg",
  "expires_at": "2024-05-01T13:00:00Z"
}
```

规则：
- 服务端**必须**校验能解码（`image` crate），解码失败 `415 IMAGE_INVALID`。
- 长边 > `max_edge` 时等比缩放；`keep` 保留原格式。
- 暂存于 `<data_dir>/covers/<id>`，TTL 1 小时，未使用自动清理；`GET /api/v1/covers/{id}` 可取回（供上传后预览）。
- 写入成功（`PUT /tags` 里引用过后）即可删除。

---

### 3.8 `DELETE /api/v1/covers/{id}`

显式删除暂存封面。`204`。幂等（不存在也 `204`）。

---

### 3.9 `POST /api/v1/lookup`

按文本搜索候选（对应旧 `fetch_id3_by_title`）。

```jsonc
{
  "query": {
    "title": "稻香",
    "artist": "周杰伦",        // 可选
    "album": "魔杰座",         // 可选
    "duration_ms": 269000      // 可选，用于打分
  },
  "sources": ["netease", "migu", "kugou"],   // 见下表；"smart" 会自动展开为全部可用源
  "mode": "single",            // single | smart
  "limit_per_source": 10,
  "include_lyric": false
}
```

响应 200：

```jsonc
{
  "results": [ /* Candidate[] */ ],
  "sources": [
    { "id": "netease", "ok": true,  "count": 10, "error": null },
    { "id": "kugou",   "ok": false, "count": 0,
      "error": "音源请求失败: 酷狗签名校验失败" }   // 字符串，原样透传平台侧的失败原因
  ]
}
```

规则：
- **单源失败不影响整体**：降级为 `sources[].ok=false`，HTTP 仍 200；只有**全部**源失败才返回 `502 ALL_SOURCES_FAILED`。
- `sources[].error` 是**字符串**（不是错误信封），内容为平台原始失败原因（如网易云 `code=-462` 风控），前端直接展示即可（D22）。
  （旧代码 `MusicResource.fetch_id3_by_title` 用 `except: return []` 把失败伪装成"没搜到"，用户无法区分是网络问题还是真没歌。）
- `mode=single`：结果按源顺序拼接，各源内部保持平台返回的顺序。
- `mode=smart`：合并全部源后按 §5 打分，`score >= 1` 才保留，降序，最多返回 15 条，字段带 `score`。
- `sources` 含 `"smart"`（或 `mode=smart`）时后端自行展开为全部可用源并打分排序。
- `sources` 里出现不认识的 id（如 `"qmusic"`）不会报错，会出现在响应的 `unknown_sources` 里并跳过。

#### 音源现状（2026-12 实测）

| id | 搜索 | 歌词 | 实现要点 |
|---|---|---|---|
| `netease` | ✅ | ✅ | weapi 加密走**客户端端点** `/weapi/cloudsearch/pc`（AES-128-CBC/RSA；`/weapi/cloudsearch/get/web` 已废，实测 0/6 成功），失败回退明文 `/api/search/get/web`。`-462` 是**按 IP 成波出现**的风景（一波持续 1~5 分钟，波内几乎全失败、波间几乎全成功）；UA、伪造设备 cookie、`_ntes_nuid`、NMTID、Cookie 罐、`eapi` vs `weapi` 均**实测无影响**。对策只有轻限速（600ms）+ 一次重试 |
| `migu` | ✅ | ✅ | `MIGUM2.0/v1.0/content/search_all.do`；歌词取结果里的 `lyricUrl` 直链（旧 `music.migu.cn/v3/api/...` 已 301 失效）；封面是 **webp**，写入前会转 jpeg（D21） |
| `kugou` | ✅ | ✅ | `complexsearch` + `MD5(固定模板)` 签名（参数必须与签名串完全一致）；歌词 `lyrics.kugou.com` 只传 FileHash，服务端直接给 `fmt=lrc`（无需解 KRC） |
| ~~`qmusic`~~ | ❌ | ❌ | **已下线**：`musicu.fcg` 无 `sign`/cookie 时返回空列表，旧实现同样失效 |
| `acoustid` | ⬜ | — | 需要 `fpcalc`，尚未实现；`features.fingerprint=false` |

---

### 3.10 `POST /api/v1/lookup/fingerprint`

声学指纹识别（对应旧 `acoustid`）。

```jsonc
{ "path": "/music/unknown/01.flac" }
```

```jsonc
{
  "duration_ms": 271000,
  "results": [
    { "source": "acoustid", "source_id": "9c8f...", "title": "...", "artist": ["..."],
      "album": "...", "albumartist": [], "year": null, "cover_url": null,
      "score": 0.95 }
  ]
}
```

- 依赖 `fpcalc` 可执行文件（配置 `--fpcalc-path`，或直接调用仓库自带的 `fpcalc_linux`；`GET /meta` 的 `features.fingerprint` 反映可用性）。
- `fpcalc` 不可用 → `503 FINGERPRINT_UNAVAILABLE`。
- 该接口是**同步**的（单个文件约 1s）。
- 实测（2026-08，`fpcalc 1.6.1`）：0.5s 的素材会报 `fpcalc: Empty fingerprint`（Chromaprint 需要十几秒以上的音频）；
  40s 素材可正常出指纹，Acoustid 返回 `{"status":"ok","results":[]}`（合成音频不在其库中），接口输出 `{duration_ms, results: []}`。
- 需要在环境里提供 `fpcalc`：`MTW_FPCALC=/path/to/fpcalc`，或直接 `nix shell nixpkgs#chromaprint`。
  `GET /meta` 的 `features.fingerprint` 反映可用性。

---

### 3.11 `GET /api/v1/lyric`

| 参数 | 说明 |
|---|---|
| `source` | 音源 id，必须 `can_lyric=true` |
| `id` | `Candidate.lyric_id`（缺省时等于 `source_id`；对前端是不透明串） |

```jsonc
{
  "source": "netease",
  "id": "185809",
  "format": "lrc",              // lrc | plain | krc
  "has_timestamps": true,
  "lyrics": "[00:00.00]稻香\n[00:01.20]..."
}
```

要求：
- 后端负责**归一化为 LRC 文本**。酷狗返回的 KRC 是包装过的格式，必须解析成 LRC 再返回（`format:"lrc"`）；解析失败则 `format:"krc"` + `has_timestamps:false` 并保留 `raw` 字段，前端提示"该源歌词格式不支持写入"。
  （旧代码把 KRC 的 base64 原文直接写进 `lyrics` 标签，等于把乱码存进用户文件 —— 必须修。）
- 无歌词 → `404 LYRIC_NOT_FOUND`。
- 音源不支持歌词（`acoustid`/`smart`）→ `400 LYRIC_UNSUPPORTED`。

**不提供歌词翻译接口。**

---

### 3.12 `POST /api/v1/autotag/jobs`

批量自动刮削（对应旧 `batch_auto_update_id3`）。**始终异步**，返回 202。

```jsonc
{
  "paths": ["/music/inbox"],           // 文件或目录
  "recursive": false,                  // 目录是否递归（默认只第一层，与旧行为一致）
  "sources": ["netease", "migu", "qmusic", "kugou"],
  "mode": "strict",                    // loose | strict，见 §5
  "only_empty": false,                 // true = 只填当前为空的字段，不覆盖已有标签
  "write": { "lyrics": true, "cover": true },
  "rename": false,                     // 是否按 §4 模板重命名命中文件
  "rename_template": "${artist}/${album}/${tracknumber}. ${title}",
  "on_conflict": "skip"                // 重命名冲突时：skip | suffix | fail
}
```

响应 202：

```jsonc
{ "job": { "id": "j_01HXY...", "kind": "autotag", "state": "queued", "progress": { "total": 0, "done": 0, "ok": 0, "failed": 0, "skipped": 0 } } }
```

行为规范：
- 源按 `sources` 顺序**逐个尝试，命中即停**（与旧行为一致，但读取当前文件标签来判定，而非文件名）。
- 命中后按 §5 的阈值判定；不命中记 `state:"skipped"`，**不写入任何字段**。
- 每个文件的结果**同时**写入 `Job.items` 和 `records`（供文件列表显示角标）。
- 文件级错误不中断作业；作业级错误（如库根不可写）→ `state:"failed"` + `error`。
- 并发：默认 4 个工作协程，每个音源有独立限速器（见 §5.4）。
- `paths` 里的**目录**按 `recursive` 展开为音频文件（默认只第一层）；结果按路径排序去重后作为作业条目。
- `sources` 缺省为全部可用源；`mode` 缺省 `strict`；`write.lyrics`/`write.cover` 缺省 `true`。
- 每个文件的结果**同时**写入 `job_item` 与 `record`（后者用于 `fs/list` 角标）。
- **注意**：没有标签的文件会用文件名当标题去搜，`strict` 下也可能命中同名的无关歌曲。批量前建议先看 `job_item` 列表，或开 `only_empty: true` 只补空字段。

---

### 3.13 `GET /api/v1/jobs`

作业历史列表（分页）。

| 参数 | 说明 |
|---|---|
| `kind` | `autotag`\|`batch_tags`\|`tidy` |
| `state` | `queued`\|`running`\|`done`\|`failed`\|`canceled` |
| `page` / `page_size` | 分页 |

```jsonc
{ "page": 1, "page_size": 20, "total": 3, "items": [ /* Job[]，不含 items 明细 */ ] }
```

---

### 3.14 `GET /api/v1/jobs/{id}`

| 参数 | 说明 |
|---|---|
| `items_page` / `items_page_size` | 默认 1 / 50 |
| `items_state` | 过滤 `ok\|failed\|skipped\|canceled` |

返回 `Job` 对象，并附：

```jsonc
{
  "...": "Job 字段",
  "items": { "page": 1, "page_size": 50, "total": 120, "items": [ /* JobItem[] */ ] }
}
```

---

### 3.15 `GET /api/v1/jobs/{id}/events`

`text/event-stream`，推送进度，避免轮询。

```
event: progress
data: {"total":120,"done":37,"ok":35,"failed":2,"skipped":0}

event: item
data: {"path":"/music/a.flac","state":"ok","source":"netease","score":6,"matched":{"title":"稻香"}}

event: done
data: {"state":"done","finished_at":"2024-05-01T12:05:00Z"}
```

- 客户端断线重连后从头推送当前进度快照（无 `Last-Event-ID` 追赶语义，`items` 用 §3.14 分页补）。
- 作业已结束时直接返回快照 + `done` 事件后关闭。

---

### 3.16 `POST /api/v1/jobs/{id}/cancel`

`202`，`state` 变为 `canceled`（已在处理中的文件允许完成）。已完成作业返回 `409 JOB_FINISHED`。

---

### 3.17 `GET /api/v1/records`

| 参数 | 说明 |
|---|---|
| `prefix` | 只返回该目录下的记录（用于列表页） |
| `state` | `ok\|failed\|skipped` |
| `page` / `page_size` | 分页 |

```jsonc
{ "page": 1, "page_size": 100, "total": 234, "items": [ /* Record[] */ ] }
```

- 记录引用不存在的文件时**不删除**记录，而是标 `"missing": true`（旧代码在 GET 里静默删数据，属于 GET 有副作用，必须改）。

---

### 3.18 `POST /api/v1/tidy`

按标签分组移动文件（对应旧 `tidy_folder`）。

```jsonc
{
  "paths": ["/music/inbox"],
  "root": "/music/sorted",              // 目标根（可位于 library_root 内任意位置）
  "group_by": ["albumartist", "album"], // 1~3 级；字段见下表
  "unknown": "未知",
  "recursive": false,
  "dry_run": true,                      // 默认 true，前端确认后才传 false
  "on_conflict": "suffix"               // skip | suffix | fail
}
```

`group_by` 允许字段：`title` `artist` `album` `albumartist` `release_type` `genre` `language` `comment` `year`。

响应 200：

```jsonc
{
  "dry_run": true,
  "moves": [
    { "from": "/music/inbox/a.flac", "to": "/music/sorted/周杰伦/魔杰座/a.flac", "status": "ok" },
    { "from": "/music/inbox/b.flac", "to": "/music/sorted/周杰伦/魔杰座/b.flac", "status": "conflict" }
  ],
  "created_dirs": ["/music/sorted/周杰伦", "/music/sorted/周杰伦/魔杰座"]
}
```

规则：
- **只移动不改名**（与旧行为一致）。
- 移动成功后同步迁移 `record` 主键（`status:"ok"` 的每个 move）；`dry_run` 不动记录。
- 目录名同样做非法字符清洗；`/` 在目录名中替换为 `_`。
- 空值 → 使用 `unknown` 占位。
- 冲突时按 `on_conflict` 处理：`skip` 跳过、`suffix` 加 ` (2)`、`fail` 整批中止并回滚已移动文件（`moves` 里 `status:"rolled_back"`）。实测 `suffix` 生成 `mp3 (2).mp3` 且原文件不受影响。
  （旧代码 `shutil.move` 会**静默覆盖**同名文件，属于数据丢失风险，必须修。）

---

### 3.19 `GET /api/v1/stream`

**把音频文件的原始字节当 HTTP 资源交付**，供前端试听。不转码、不重封装、不解码。

| 参数 | 说明 |
|---|---|
| `path` | 音频文件路径（§1.2），必须是 `allow_ext` 内的扩展名 |

响应头：

| 头 | 说明 |
|---|---|
| `Content-Type` | 按扩展名给：`flac→audio/flac`、`mp3→audio/mpeg`、`m4a→audio/mp4`、`wav→audio/wav`、`aiff→audio/aiff`、`ogg/opus→audio/ogg`、`ape→audio/x-ape`、`wv→audio/x-wavpack`、`mpc→audio/x-musepack`、`dsf→audio/x-dsf`、`dff→audio/x-dff` |
| `Accept-Ranges` | 恒为 `bytes` |
| `Content-Length` | 整段时是文件大小，分片时是分片长度 |
| `Content-Range` | 仅 `206`：`bytes <start>-<end>/<total>` |
| `Last-Modified` | 文件 mtime（IMF-fixdate） |

行为：

- 无 `Range` 头 → `200` + 完整文件。
- `Range: bytes=a-b` / `bytes=a-` / `bytes=-n` → `206` + 对应字节区间；末尾越界按文件长度截断；
  多区间只取**第一个**（与浏览器/播放器实际行为一致）。
- 越界或非法（`start >= size`、`a > b`、非数字）→ `416 RANGE_NOT_SATISFIABLE`，
  带 `Content-Range: bytes */<total>`。
- 非 `bytes` 单位的 `Range` 视为没写，返回 `200` 整段。
- **流式输出**（64 KiB 分块），不把整个文件读进内存：DSF/DFF 动辄几百 MB。
- `HEAD` 与 `GET` 同头，无 body。
- **FLAC 开头的非标准 ID3v2 块会被跳过**（D30）：`<ID3v2.3 …>fLaC` 布局里，`Content-Length`/
  `Content-Range` 与 `Range` 都算在切掉前缀之后的音频字节上（浏览器看到的是一个以 `fLaC`
  开头的资源）。没有前缀、或前缀后不跟 `fLaC` 时原样输出。

错误：`404 PATH_NOT_FOUND`、`400 PATH_INVALID`、`403 PATH_NOT_DIR`、`415 UNSUPPORTED_FORMAT`、
`416 RANGE_NOT_SATISFIABLE`。

> 可播性不在服务端判断：前端用 `Audio().canPlayType()` 探当前浏览器（navidrome 的
> `browserProfile` 同一思路），探到的容器才给播放器，否则只给提示。mp3 / flac / m4a /
> ogg / opus / wav 在现代浏览器里都能放；ape / wv / mpc / dsf / dff 放不了。服务端不转码（§9、D29）。

---

### 3.20 `POST /api/v1/records/reconcile`

文件被**应用外**移动/改名（`mv`、文件管理器）之后，`record` 的主键还停在旧路径上。
这个端点按**文件身份**把「旧路径已消失」的记录认领到新路径（D33）；`fs/list` 只在当前目录做同样的事，
这个是全库兜底。

```jsonc
{
  "paths": ["/"],            // 默认整个曲库根；可给多个文件或目录
  "recursive": true,         // 目录是否递归（默认 true）
  "dry_run": true            // 默认 true，只报告不改库
}
```

响应 200：

```jsonc
{
  "scanned": 12034,          // 扫到的音频文件数
  "candidates": 87,          // 其中「没有记录、参与认领」的
  "adopted": [ { "from": "/inbox/a.flac", "to": "/music/A/a.flac" } ],
  "dry_run": false
}
```

匹配规则：

1. `(dev, ino)` 相等 —— 同盘 `mv`/改名，inode 不变，最可靠；
2. 否则 `(size_bytes, mtime_ns)` 相等 —— 跨盘 `mv`（copy+delete）会换 inode，但保留大小与 mtime；
3. **只有旧路径真的不存在时才认领** —— 否则 `cp -p` 出来的副本会把原件的记录抢走（顺带避开 inode 复用）。

已有记录的新路径不会被覆盖；`dry_run` 只报告。

---

### 3.21 `POST /api/v1/fs/delete`

从曲库里**真正删掉文件**（`remove_file`，没有回收站）。用于清掉坏文件/重复文件。

```jsonc
{
  "paths": ["/儿歌/宝宝巴士 - 五指歌.mp3"],
  "dry_run": false           // 可选，只校验不删
}
```

响应 200（逐条结果，一条失败不影响其它）：

```jsonc
{
  "items": [
    { "path": "/儿歌/宝宝巴士 - 五指歌.mp3", "ok": true,  "error": null },
    { "path": "/儿歌",                    "ok": false, "error": "只支持删除文件，不支持删除目录" }
  ],
  "dry_run": false
}
```

规则：

- **只删文件**：目录一律拒绝（递归删目录的风险不值得，需要时自己 ssh）。
- 路径必须在曲库内：`..`、符号链接逃逸由 `Library::resolve_existing` 拦掉（`404 PATH_NOT_FOUND` / `400 PATH_INVALID`）。
- 删成功后同时清掉该文件的 `record`（角标不会留成 `missing`）。
- 不做回收站/软删除：前端必须二次确认。

---

## 4. 变量模板

用于 `patch` 里任何字符串字段，以及 `filename`（重命名）与 `rename_template`。

| 变量 | 含义 |
|---|---|
| `${title}` | 标题 |
| `${artist}` | 艺术家（多值以 `,` 连接） |
| `${albumartist}` | 专辑艺术家（同上） |
| `${album}` | 专辑 |
| `${genre}` | 风格（多值以 `,` 连接） |
| `${year}` | 年份（整数，无则空） |
| `${tracknumber}` | 音轨号（整数） |
| `${discnumber}` | 光盘编号（整数） |
| `${filename}` | 原始文件名（不含扩展名） |
| `${ext}` | 扩展名（不含点） |

规则：
- 语法仅 `${name}`。**不使用模板引擎**（旧实现引入 Mako 只为 7 个变量，属于过重依赖）；单层替换，不支持表达式、不支持嵌套。
- 未定义变量 → 替换为空串（旧实现会抛异常中断整批写入）。
- 变量取的是「**写入前的当前值 + 本次 `patch` 覆盖**」。即同一次请求里既写 `title` 又用 `${title}` 重命名时，拿到的是**新值**（实现验证：若只取写入前值，`${title}` 会得到空串，重命名永远不生效）。
- 同一次请求内按字段顺序求值，一个字段的模板不可引用另一个字段的结果（避免顺序歧义）。
- 结果清洗：路径分隔符 `/`、`\`、`\0` 与控制字符替换为 `_`；首尾空白与 `.` 去掉；空结果 → 该字段视为未提供（不写入）。
- 长度上限 255 字节（UTF-8 截断在字符边界）。

示例（重命名）：`rename_template: "${artist}/${album}/${tracknumber}. ${title}"` → `周杰伦/魔杰座/1. 稻香.flac`

---

## 5. 匹配与打分

### 5.1 `score(a, b)` —— 单字段相似度

归一化：两侧转小写 → 去掉所有空白 → 若含非简体中文则统一转为简体（`zhconv`）。
（旧实现 `issimp()` 判定后再 `convert`，对"繁简混排"会漏转，v1 一律走 `convert(.., zh-cn)`，幂等且更稳。）

| 情况 | 分值 |
|---|---|
| 归一化后相等 | 2 |
| 一方包含另一方（含空串保护） | 1 |
| 其他 | 0 |

### 5.2 候选总分

```
title_score  = score(query.title,  cand.title)
artist_score = 多值候选时：取 cand.artist 中**最好的两个**分别算分后相加
               单值时：score(query.artist, cand.artist)
album_score  = score(query.album, cand.album)

duration_penalty = |query.duration_ms − cand.duration_ms| 分档：
                     ≤ 2s → 0，≤ 5s → -1，≤ 15s → -2，其余 → -3
                     （任一侧缺时长或为 0 → 0，不扣分）

若 query.artist 存在且 artist_score == 0 → artist_score = -2     // 歌名对但歌手不对，强惩罚
若 query.artist 为空 且 artist_score >= 1 且 title_score >= 1 → title_score = 2  // 歌手名混在标题里

total = title_score + artist_score + album_score + duration_penalty
```

`duration_ms` 是唯一能区分「同名不同版本」的证据：平台只精确到秒，所以 2s 内算取整噪声；
实测同一首 `She` 的候选里混着 91s 的片段和 277s 的伴奏，标题/歌手/专辑全对也拿 4 分，
旧逻辑下 strict 会直接采纳。加时长后这两条被压到 1 分，strict 拒绝。

`query` 字段缺失时，对应项按 `title` 兜底（与旧行为一致，避免因缺专辑名而全盘归零）。

### 5.3 判定阈值

| 用途 | 条件 |
|---|---|
| `mode=strict`（批量刮削默认） | `total >= 3` 且 `title_score >= 2`（时长差 >15s 扣 3 分，几乎必然被拒） |
| `mode=loose` | `title_score == 2`（只要标题完全一致） |
| `mode=smart`（候选排序） | 保留 `total >= 1`，按 `total` 降序，取前 15 |

旧实现 strict 只判 `sum >= 3`，可能出现"标题模糊匹配 + 歌手匹配"总分凑够 3 却写错歌的情况；v1 增加 `title_score >= 2` 的硬性条件。

### 5.4 限速

- 每音源独立令牌桶：默认 `2 req/s`，突发 `4`；可通过启动参数覆盖。
- 单次作业并发工作协程 4，音源内部再串行化，避免触发平台风控。

---

## 6. 错误码

| HTTP | code | 说明 |
|---|---|---|
| 400 | `BAD_REQUEST` | 参数缺失/格式错误 |
| 400 | `PATH_INVALID` | 路径越界、含 `..`、非法字符 |
| 400 | `BATCH_TOO_LARGE` | 同步批量超阈值 |
| 400 | `LYRIC_UNSUPPORTED` | 该源无歌词能力 |
| 403 | `PATH_NOT_DIR` | 期望目录 |
| 403 | `PERMISSION_DENIED` | 文件系统权限不足 |
| 404 | `PATH_NOT_FOUND` | 路径不存在 |
| 404 | `COVER_NOT_FOUND` | 无封面 |
| 404 | `LYRIC_NOT_FOUND` | 无歌词 |
| 404 | `JOB_NOT_FOUND` | 作业不存在 |
| 409 | `PATH_BUSY` | 同路径正在写入 |
| 409 | `RENAME_CONFLICT` | 目标文件名已存在 |
| 409 | `JOB_FINISHED` | 作业已结束，无法取消 |
| 413 | `PAYLOAD_TOO_LARGE` | 请求体超限 |
| 415 | `UNSUPPORTED_FORMAT` | 扩展名不在支持列表内 |
| 416 | `RANGE_NOT_SATISFIABLE` | `Range` 请求越界或格式非法（`/stream`） |
| 415 | `IMAGE_INVALID` | 图片解码失败 |
| 422 | `TAG_WRITE_FAILED` | 写标签失败（容器不支持该字段、文件损坏等） |
| 422 | `TAG_READ_FAILED` | 读标签失败（文件损坏） |
| 502 | `ALL_SOURCES_FAILED` | 所有音源均失败 |
| 503 | `FINGERPRINT_UNAVAILABLE` | fpcalc 不可用 |
| 507 | `NO_SPACE` | 磁盘空间不足 |

`CODE` 一经发布不重命名；语义变更用新 code。

---

## 7. 格式支持矩阵

### 7.1 原生引擎（lofty 0.26，纯 Rust，默认）

| 扩展名 | 读 | 写 | 标签容器 | 备注 |
|---|---|---|---|---|
| flac | ✅ | ✅ | Vorbis Comments | `RELEASETYPE`/`LANGUAGE` 用自定义键 |
| mp3 | ✅ | ✅ | ID3v2 | `TXXX:MusicBrainz Album Type` |
| ape | ✅ | ✅ | APEv2 | 不支持 `release_type`（进 `warnings`） |
| wav | ✅ | ✅ | ID3v2 chunk | |
| aiff | ✅ | ✅ | ID3v2 | |
| wv (WavPack) | ✅ | ✅ | APEv2 | |
| m4a / mp4 | ✅ | ✅ | iTunes ilst | |
| ogg (Vorbis) | ✅ | ✅ | Vorbis Comments | |
| opus | ✅ | ✅ | Vorbis Comments | |
| mpc (Musepack) | ✅ | ✅ | APEv2 | |
| dsf | ✅ | ✅ | ID3v2 | 需 lofty ≥ 0.26 |
| dff (DSDIFF) | ✅ | ✅ | ID3v2 / Text Chunks | 需 lofty ≥ 0.26 |

### 7.2 不支持的容器（wma / tta / 其它）

**明确不解析、不写入**（D10）：纯 Rust 的 lofty 不支持 ASF/WMA 与 TTA，为这两种罕见格式引入 ffmpeg 子进程与“整文件重封装”不划算。

| 扩展名 | 读 | 写 | 行为 |
|---|---|---|---|
| tta | ❌ | ❌ | 默认不出现在文件列表；`include_unsupported=true` 时可见且 `supported:false` |
| wma / asf / wmv | ❌ | ❌ | 同上 |
| 其它非音频 | ❌ | ❌ | 同上；`.lrc`/`.txt` 等旁挂文件既不识别也不写入（D32），列表里 `supported:false` |

直接对这类路径调 `GET /tags` / `PUT /tags` → `415 UNSUPPORTED_FORMAT`。

### 7.3 与旧实现的事实差异

- **wma 旧代码确实可写**（`component/music_tag/asf.py` 实现了 ASF 标签与 `WM/Picture` 封面），v1 **主动舍弃**。已确认自用曲库无此格式；若将来真遇到，按 D16 的升级路径加回即可。
- **tta 在旧代码里实际上不可用**：`component/music_tag/__init__.py:62` 的模块列表里没有 `tta`，mutagen 虽有 `TTA` 类但无对应 `AudioFile` 子类 → `load_file()` 抛 `NotImplementedError`。它却被写进 `ALLOW_TYPE`，结果是“列表里看得见、点一下就报错”。v1 直接不让它出现。
- 前端不再需要区分 `writable_ext` / `readonly_ext`（能力矩阵已变为单一集合），但仍必须从 `GET /meta` 读 `allow_ext`，**不得硬编码**（D18）。

### 7.4 写入规则矩阵（实测确定）

每个容器用自己的 tag 类型直写，**字段→key 的映射固定如下**：

| 容器 | lofty tag 类型 | artist 多值 | lyrics | 年 / 日期 | release_type | 封面 |
|---|---|---|---|---|---|---|
| flac / ogg / opus | `VorbisComments` | 多个 `ARTIST` 项 ✓ | `LYRICS` | `DATE` | `RELEASETYPE` | `PICTURE` / `METADATA_BLOCK_PICTURE` ✓ |
| mp3 / wav / aiff | `Id3v2Tag`（v2.4） | 单个 `TPE1`，多值以 `\0` 分隔 ✓ | `USLT` | `TDRC` | `TXXX:MusicBrainz Album Type` | `APIC` ✓ |
| ape / mpc / wv | `ApeTag` | 多个 `Artist` 项 ✓（建议仍用 `/` 连接以兼容老播放器） | `Lyrics` | `Year`（**仅年份**） | `MUSICBRAINZ_ALBUMTYPE` | `Cover Art (Front)` 二进制 ✓ |
| m4a / mp4 | `Mp4Ilst` | `©ART` 单值 | `©lyr`（**单值**） | `©day` | `----:com.apple.iTunes:MusicBrainz Album Type` | `covr`（回读 pic_type = Other） |

强制规则：

1. **每个字段只写一个 canonical 键**。不要同时写 `LYRICS` 与 `UNSYNCEDLYRICS`（旧实现双写导致播放器里出现两份歌词），也不要同时写 `DATE` 与 `YEAR`。
2. **`year` / `date` 统一走 `RecordingDate`**（ID3→TDRC、Vorbis→DATE、Mp4→©day、APEv2→Year）。`ItemKey::Year` 在不支持的容器上会被拒绝（实测：Id3v2 / Mp4 返回 false）。
3. **`lyrics` 按容器选键**（Id3v2 用 `UnsyncLyrics`→USLT；其余用 `Lyrics`）。`ItemKey::Lyrics` 在 Id3v2 上直接被拒。
4. **WAV / AIFF 必须显式插入 Id3v2 标签**：WAV 默认主标签是 `RiffInfo`（写不了歌词/多值），AIFF 初始根本没标签。
5. **APEv2 必须走专用 `ApeTag`**：写多值/封面前提是直接操作 `ApeTag`；封面要手工组装 `"cover.jpg" + \0 + 图片字节` 写入 `Cover Art (Front)`，走通用 `Picture` 转换会丢失（见 D19）。APEv2 没有独立的 `TrackTotal` 键，用 `Track = "1/10"` 形式携带总数。
6. **非标准歌词帧要迁移**：`TXXX:lyrics`（网易云等 tagger 写的，实际曲库里很常见）不在 lofty 的 `ItemKey` 映射表里，读取时要兜底识别，写 `lyrics` 时连同旧帧一起删掉 —— 否则清空歌词后回退读取会把它「复活」。
7. **FLAC 开头不许留 ID3v2**：规范里 FLAC 只有 Vorbis comment（Xiph FAQ：FLAC tags 是唯一"必需且保证支持"的标签系统，参考解码器只是容错跳过 ID3）。实际曲库里存在 `<ID3v2.3 …>fLaC` 这种外部工具（网易云那套）写的文件，两套标签会互相矛盾（同一文件两个 album）。`strip_id3` 默认开：写入时先把 Vorbis 缺的字段从 ID3 块搬过来，保存后按 `10 + ID3Size (+footer)` 字节切片剥掉前缀（临时文件 + rename，不动音频数据）。**没写标签时也不妨碍试听**：`/stream` 直出时同样跳过这段前缀，否则 Firefox 放不了（§3.19、D30）。
8. **FLAC 元数据块顺序统一规整**：写入（含封面）之后把 `PADDING` 收到最后、只留一块，长度调到让元数据区总长不变，并把 lofty 产生的 `STREAMINFO, PADDING, VC, PICTURE` 整回 `STREAMINFO, …, VC, PICTURE, PADDING`（D31）。不影响标签内容，只是文件大小不再随每次编辑增长。

### 7.5 实测记录（lofty 0.26.0，本机 ffmpeg 生成素材）

在 8 种容器上跑完整「写全量字段 + 写封面 → 重新读取」回环，以下均为**实测现象**，实现时按此验证：

| 现象 | 结论 |
|---|---|
| `tta` 读取直接报 `failed to parse file` | 确认 lofty 无 TTA 支持，D10 成立 |
| 通用 `lofty::Tag` 层 `push()` 多值 → 回读只剩最后一个 | 通用层内部用 insert/去重语义；**改用格式专用 tag 类型 + `push`** 后多值完整保留 |
| 通用 `Tag` 层写 APEv2 封面 → 文件里没有 `Cover Art` 项 | 同上，直接操作 `ApeTag` + 手工二进制项后成功（ffprobe 报 `attached_pic=1`） |
| WAV 默认标签是 `RiffInfo` | 必须插 `Id3v2`；插后歌词/多值/封面均正常 |
| `ItemKey::Year` 在 Id3v2 / Mp4 返回 `false` | 统一改用 `RecordingDate` |
| `ItemKey::Lyrics` 在 Id3v2 返回 `false` | 改用 `UnsyncLyrics`（USLT） |
| `TXXX:lyrics`（网易云等 tagger 的非标准歌词帧）`ItemKey` 查不到 | lofty 把它藏进 `Tag` 的 `companion_tag`（`GlobalOptions::preserve_format_specific_items` 默认开），要走 `Id3v2Tag::from(tag)` 的帧列表才看得到（§7.4 规则 6） |
| `<ID3v2>fLaC` 结构的 flac：ID3 里 album/歌词与 Vorbis 不一致 | 只认 Vorbis 的工具看不到、优先读 ID3 的工具显示错；剥掉前缀后音频流 MD5 不变（实测 `0555596cae0f6264ff093a08e69d30ed`） |
| Mp4 封面回读 `pic_type = Other` | ilst 的 `covr` 不存图片类型，属预期 |
| Id3v2 输出为 **v2.4**（`0400`） | 多值用 `\0` 分隔，符合 v2.4 规范；若目标环境有老播放器，可降级写 v2.3（此时多值拼成 `/`） |
| 写入后音频流不变、时长/采样率/位深不变 | 纯标签操作，不重新编码 |

> 尚未实测：`.ape` / `.mpc` / `.dsf` / `.dff`（ffmpeg 无编码器，无法生成测试素材）。其中 APEv2 行为已用 `.wv` 验证（同一 tag 类型），DSF/DFF 的 ID3v2 写入需在实现时用真实文件补验。

---

### 7.6 实现与验证状态（`rust/` 工程）

已实现并通过测试（`cargo test`，17 单元 + 5 集成）：

| 能力 | 状态 |
|---|---|
| 12 种扩展名的读标签 / 写标签（8 种有素材的容器做了完整回环） | ✅ |
| 三态 patch（缺省不改 / `""` 清空 / 有值设置） | ✅ |
| 多值 artist/genre（Vorbis / ID3v2.4 / Mp4 原生多值；APEv2 用 `/` 连接） | ✅ |
| 封面写入 + 读取 + `GET /cover` 缩略图与 ETag/304 | ✅ |
| 只写内嵌标签（`.lrc` / `cover-*` 旁挂已移除，D32） | ✅ |
| 重命名（冲突时 409，绝不覆盖） | ✅ |
| `dry_run` 不落盘 | ✅ |
| 路径越界（`..`、符号链接逃逸）拒绝 | ✅ |
| 自然排序（`9.flac < 10.flac`）、大小/时间排序 | ✅ |
| 匹配打分（繁简归一、多歌手、-2 惩罚、strict/loose 阈值） | ✅ |
| `POST /lookup`（网易云 / 咪咕 / 酷狗 + smart 打分排序） | ✅ |
| `GET /lyric`（3 源，均归一化为带时间轴的 LRC） | ✅ |
| 平台封面 webp → jpeg 规整 | ✅ |
| SQLite（`record` / `job` / `job_item` 三张表 + 重启恢复） | ✅ |
| 作业队列 `POST /autotag/jobs`、`GET /jobs`、`GET /jobs/{id}`、SSE `/events`、取消 | ✅ |
| `GET /records`（`missing` 标记不删数据） | ✅ |
| `POST /records/reconcile`（文件被 `mv` 后按身份认领，D33） | ✅ |
| `POST /fs/delete`（只删文件，删后清 record，D37） | ✅ |
| `fs/list` 的 `record` 角标、`PUT /tags` 成功写记录 | ✅ |
| `PUT /tags/batch`（同步 ≤100 文件 / 超阈值转作业） | ✅ |
| `POST /tidy`（`dry_run` 默认 true、`skip`/`suffix`/`fail` 三种冲突策略） | ✅ |
| `POST /lookup/fingerprint`（fpcalc + Acoustid，`fpcalc` 缺失时 503） | ✅ |

至此 v1 契约 **§3.1–§3.21 全部实现**（共 21 个端点，含封面 CRUD、记录认领与删文件）。

仍未验证：`.ape` / `.mpc` / `.dsf` / `.dff`（ffmpeg 无法生成素材）。其中 APEv2 行为已用 `.wv` 覆盖，DSF/DFF 的 ID3v2 写入需要真实文件补验。

---

## 8. 旧接口 → 新接口映射

| 旧（Django） | 新（v1） | 变化 |
|---|---|---|
| `POST /api/file_list/` | `GET /fs/list` | 改为 GET；加 `q`、`sort`、`truncated` |
| `POST /api/music_id3/` | `GET /tags` | 封面改为 URL；`artwork` 拆成 `cover` 对象 |
| `POST /api/update_id3/` | `PUT /tags` | 三态语义；`dry_run`；重命名显式开关 |
| `POST /api/batch_update_id3/` | `PUT /tags/batch` | 超阈值自动转 Job |
| `POST /api/fetch_id3_by_title/` | `POST /lookup` | 单源失败可区分；smart 合并到此 |
| `POST /api/fetch_lyric/` | `GET /lyric` | 归一化为 LRC |
| `POST /api/translation_lyc/` | — | **删除** |
| `POST /api/batch_auto_update_id3/` | `POST /autotag/jobs` | **改为真异步**（旧实现是同步阻塞 HTTP 的 bug） |
| `POST /api/tidy_folder/` | `POST /tidy` | 加 `dry_run`、`on_conflict` |
| `POST /api/upload_image/` | `POST /covers` | 返回 id 而非 base64 |
| `GET /api/record/` | `GET /records` | GET 不再删数据；按 path 索引 |
| — | `GET /stream` | 新增：原始字节 + `Range`，供试听；不转码 |
| `GET /api/active_queue/`、`/api/clear_celery/` | `GET /jobs`、`POST /jobs/{id}/cancel` | 换成显式作业模型 |
| — | `GET /jobs/{id}/events`（SSE） | 新增，替代轮询 |
| `GET /api/task1/`、`task2`、`full_scan_folder` | — | **删除**（索引链路随 Subsonic 一起移除） |
| `/api/token/`、`/user/info/` | — | **删除**（前置代理鉴权） |
| `/rest/*`（Subsonic） | — | **删除** |

---

## 9. 非目标（v1 不做，但预留）

- ~~音频播放/预览~~ → **已实现**为 `GET /api/v1/stream`（§3.19），支持 `Range` seek，**仍然不转码**（D29）：
  ape / wv / mpc / dsf / dff 在浏览器里放不了，这是容器格式的限制，不是缺功能
- 转码、CUE 分轨
- 繁简批量转换、批量文本替换、文件名拆解
- 歌词翻译
- 多用户 / 权限 / 审计
- **wma / tta 及 lofty 不支持的容器**（与旧代码的差异见 §7.3）

---

## 10. 前端技术选型

**选型：Vue 3.5 + Vite + TypeScript + Tailwind CSS + reka-ui（无样式组件）+ TanStack Query (vue-query) + Vue Router。**

理由：
1. 现有开发者是 Vue 2 背景，Vue 3 学习曲线最低；`<script setup>` + TS 对该表单型应用的收益远大于引入 Svelte/React 的重写成本。
2. 丢掉 `bk-magic-vue`（已停维护、体积大、样式难覆盖）。reka-ui 提供无样式可访问组件，Tailwind 直接实现表格/虚拟列表。
3. TanStack Query 天然适配本 API：`GET /tags`、`GET /fs/list` 都是查询，`PUT /tags` 是 mutation，失效重取；Job 进度用 SSE（§3.14）推入 cache，不再手写轮询。
4. 前端不再持有任何 base64，封面一律 `<img :src="cover.thumb_url">`，浏览器缓存 + ETag 自动生效。

页面骨架（单屏三栏，与旧 UX 对齐）：

```
┌───────────────┬────────────────────────────┬──────────────────────┐
│ 目录树/面包屑  │ 文件列表（虚拟滚动）        │ 编辑面板              │
│ - 路径输入     │ - 排序/筛选                │ - 字段表单（按显示顺序）│
│ - 快捷目录     │ - 状态角标（record.state）  │ - 封面缩略图 + 上传     │
│ - 面包屑       │ - 多选 + 批量工具条         │ - 歌词编辑器            │
│               │                            ├──────────────────────┤
│               │                            │ 候选列表（打分徽标）    │
└───────────────┴────────────────────────────┴──────────────────────┘
```

关键交互：
- 批量操作一律先 `dry_run: true` 预览，确认后再执行（旧实现直接写盘）。
- 作业进度用顶部进度条 + 可展开失败列表；支持取消。作业进度走 §3.15 的 SSE。
- 不支持格式（不在 `allow_ext` 里）：不出现或置灰，tooltip 说明原因。

---

## 11. 决策记录

| # | 决策 | 原因 |
|---|---|---|
| **D1** | **封面改为独立 URL 资源 + ETag；写封面用 `cover_id`/`url` 句柄，不再 base64** | 旧实现在 JSON 里传 base64 缩略图：① 每次多 33% 体积且 gzip 对 jpeg 无效；② 返回的是 128px 缩略图却用原图体积做 `artwork_size`，字段语义混乱；③ 无缓存，列表里每个文件都要重算缩写；④ 上传图不压缩不校验，5MB 图 base64 后 6.7MB 再随保存请求传一遍。改为 URL 后：浏览器缓存生效、原图/缩略图分离、写盘不往返搬字节。 |
| **D2** | 路径一律相对 `library_root`，响应不暴露宿主机路径 | 旧实现把绝对路径（含 `/app/media`）散落在前后端，迁移目录即全部失效 |
| **D3** | `TagPatch` 三态：缺省=不改、`null`/`""`/`[]`=清空、值=设置（`null` 的语义见 D27） | 旧实现无法清空已有标签（`if each.get("title")` 把 `""` 当"不改"） |
| **D4** | 批量刮削改为真异步作业 | 旧 `views.py:208` 直接调用 `batch_auto_tag_task(...)` 未 `.delay()`，整个批量过程阻塞在 HTTP 请求里，必超时 |
| **D5** | `GET` 永不产生副作用 | 旧 `TaskSerializer.to_representation` 在只读列表里 `Task.objects.filter(...).delete()`。**唯一例外**：`fs/list` 会把「身份一致、旧路径已消失」的记录改键到当前路径（D33）—— 不删数据、幂等、重放无副作用，且是「文件被 `mv` 后角标还能亮」的前提 |
| **D6** | 重命名/整理冲突时**绝不覆盖**，默认 `fail`/`suffix` | 旧 `os.rename`/`shutil.move` 在 POSIX 上静默覆盖同名文件，属数据丢失 |
| **D7** | 单源失败显式上报（`sources[].ok=false`） | 旧 `except: return []` 让"网络故障"与"没搜到"不可区分，用户无从排查 |
| **D8** | 记录主键用 path，重命名时同事务更新 | 旧实现按 `parent_path+filename`，改名后记录成孤儿，列表角标错乱。v1 把「写新行 + 删旧行」封在 `Store::rename_record` 的一个事务里，`PUT /tags`、批量写、autotag、`tidy` 四处改名/移动都调它；应用外的改名仍靠 `missing=true`（D24） |
| **D9** | 歌词只返回归一化 LRC | 旧酷狗 KRC 原文（base64/XML）被直接写进 `lyrics` 标签，等于往用户文件里写乱码 |
| **D10** | **wma / tta 均不支持**（读也不做） | 核实后的事实：① tta 在旧代码里**本来就不能用** —— `component/music_tag/__init__.py:62` 的模块列表没有 `tta`，mutagen 的 `TTA` 类无对应 `AudioFile` 子类，`load_file()` 直接抛 `NotImplementedError`，却仍被写进 `ALLOW_TYPE`（列表里看得见、点一下就报错）；② wma 旧代码是可写的（`component/music_tag/asf.py`），但已确认自用曲库无此格式，不值得为它引入 ffmpeg 子进程 + 整文件重封装。因此两者一律不解析、不写入；若将来真遇到，按 D16 的升级路径处理。 |
| **D11** | 去掉 Mako，模板只支持 `${var}` 单层替换 | 为 7 个变量引入模板引擎，且未定义变量会抛异常中断整批写入 |
| **D12** | 删除全部索引表与扫描链路 | `Track/Album/Artist/Genre/Folder/Attachment/Playlist/TrackFavorite` 仅被 Subsonic 与扫描任务使用（已核实），Subsonic 不做后整条链路无消费者 |
| **D28** | 响应字段**不省略**：文档里出现的数组恒返回 `[]`、可空字段恒返回 `null` | 早期实现用 `skip_serializing_if` 省掉空数组/空值（如 `warnings`、`genre`、`JobItem.source`），前端按文档访问 `warnings.length` 直接抛异常，整个编辑面板渲染失败、UI 停在"读取标签…"上且没有任何错误提示。省下的是几十字节，代价是客户端要到处判 `undefined`，且一升级就静默崩。 |
| **D27** | `TagPatch` 的清空信号：**缺省=不改，`null`/`""`/`[]`=清空**；纯空白串一并按清空处理 | 原文档把「缺省」和 `null` 写成同一个意思（都是不改），但这两个在 JSON 里是可区分的，后端实现也用 `null` 表示清空；且 `text()` 早期对 `""` 是先删 key 再写空串，读回来是 `Some("")` 而不是 `None`，等于「清空」清不干净。现统一为：只有缺省才是不改，`null` 和 `""`/`[]`/纯空白都删除该 tag。前端因此**必须省略未修改字段**，不能填 `null`——否则会静默清空用户标签。 |
| **D29** | 试听走 `GET /stream` 直出原始字节 + `Range`，**不做转码** | 转码要引入 ffmpeg 子进程与"为每个请求省一份临时文件"的复杂度，而目的是**试听**而不是播放器产品：浏览器原生能解的（mp3/flac/m4a/ogg/opus/wav）足够覆盖常见场景；ape/wv/mpc/dsf/dff 转码后才可播，但那是"把无损再压一遍"的失真路径，用户真正的消费端是 Navidrome，不是浏览器。服务端只负责分片与头，判断可播性留给前端。 |
| **D30** | `/stream` 对 FLAC 跳过开头的非标准 ID3v2 块；前端可播性改用 `canPlayType` 探测 | 实测（`She.flac`，26.7 MB，`<ID3v2.3 …>fLaC`）：Chrome/Safari 能放，Firefox 直接 `NS_ERROR_DOM_MEDIA_METADATA_ERR`——它把 ID3 头当 MP3 探，随后放弃。Navidrome/Jellyfin 有同样的 issue（navidrome#1149、navidrome#5320、jellyfin-web#2577），官方建议就是重新封装/去掉 ID3 标签。这里不用 ffmpeg：音频字节没变，只是从 `fLaC` 开始送，零成本且可 `Range` seek；`strip_id3` 写入路径本来就有同样的判定。另外把前端写死的 `PLAYABLE_EXTS` 换成 `Audio().canPlayType()` 探测（navidrome `browserProfile` 的做法），免得浏览器升级后白名单过时。 |
| **D31** | FLAC 每次写标签后**规整元数据块**：`PADDING` 收到最后、只留一块，长度调到让元数据区总长不变 | lofty 保存时的行为是「跳过旧 VORBIS_COMMENT/PICTURE，其它块（含 PADDING）保持原位，新 tag 块追加到末尾」，于是最常见的 `STREAMINFO, VC, PADDING` 会被写成 `STREAMINFO, PADDING, VC`。RFC 9639 §8.2 允许这种顺序（只有 STREAMINFO 必须在最前），所以不影响解码；但 §8.3 说 padding 的意义就是「预留空间让以后的元数据编辑原地覆盖」，而 lofty 从不复用（上游 issue #445），结果每改一次标签文件就变长一点。实测：`t.flac` 写两次 16,072 → 16,108 → 16,176 B，8 KiB padding 一直没动。现在写完统一重排并调 padding，同样的两次写入文件大小恒定 16,072 B；带 ID3 的 `She.flac` 写一次后文件 = 原件长度 − 9,131（只少了 ID3 前缀），音频字节 MD5 不变。实现上就是「读元数据区 → 去 PADDING 保留其余顺序 → 末尾补一块 PADDING」+ 临时文件 rename，和 `strip_id3` 一个套路；已经规整且长度刚好的文件会被逐字节比较拦下，不重写。 |
| **D33** | `record` 存文件身份（`dev/ino/size/mtime_ns`），文件被 **`mv` 走**后自动/手动认领，不再只认路径 |路径做主键能保证改名时同步更新（D8），但应用**外**的 `mv` 应用无从得知 from→to。于是写标签成功后 `stat` 一次，把身份存进 `record`；列表里遇到「没有记录」的条目，按 `(dev,ino)`（同盘 mv）或 `(size,mtime_ns)`（跨盘 mv）去认领**旧路径已消失**的记录，命中就用 `rename_record` 改键，角标当场恢复。只认「旧路径消失」的记录，`cp -p` 出来的副本抢不走原件的记录；`dry_run` / 全库兜底走 `POST /records/reconcile`（§3.20）。升级前的库没有身份列，直接丢弃旧 `record`（约定「历史的都当未刮削」），不做数据迁移。 |
| **D37** | 删除只删文件、不删目录、不做回收站；删成功后连 `record` 一起清 |坏文件（比如只有 ID3 标签、没有音频的「空壳」mp3）得能从界面里清掉，否则只能 ssh。但「递归删目录」一旦手滑就是灾难，且这个应用的主职是编辑标签，不是文件管理器：所以 `POST /fs/delete` 只接受文件，目录返回明确错误；路径仍受曲库边界约束。没有回收站是刻意的 —— 自建曲库通常本来就有备份/快照，做软删除反而要维护 trash 目录与清理策略；代价是前端必须二次确认并列出待删清单。删成功顺手 `DELETE FROM record`，避免记录变 `missing` 后再被 reconcile 认领回一个不存在的文件。 |
| **D32** | **只写内嵌标签**：移除 `.lrc` 与 `cover-<album>.jpg` 旁挂文件的读写（`sidecar`/`lrc_file`/`cover_file`/`has_sidecar_lrc` 全删） |原来写一次标签要在同一目录里再落两个文件，随之而来的是一堆边界：`.lrc` 与内嵌歌词谁是权威、`cover-<album>.jpg` 已存在时不覆盖却仍在 `written` 里报成功、改名后旁挂文件成为孤儿、`fs/list` 每个文件多一次 `stat` 判 `.lrc` 是否存在。而这些文件对消费端（Navidrome/Jellyfin/手机）都不是必需品 —— 它们读的是内嵌标签。统一成「标签是唯一真相」后，`fs/list` 少一次 syscall/文件，写入路径少一条分支，改名也不会再留下半新半旧的旁挂文件。已存在的旧 `.lrc`/`cover-*` **不会被自动删除**（既不读也不写，留给用户自己清）。 |
| **D35** | **无改动的写入是有效操作**：前端「预览/写入」不再被 `hasChanges` 拦住，空 `patch` 也能 `dry_run:false` 落盘 | 现实需求：「读得出但容器不干净」的文件（`<ID3v2.3>fLaC`、每改一次就变长的 PADDING）只能靠一次写入顺带修掉，而 `record` 的「已刮削」也只在**真正写入**时才置 `ok`。若按钮被「没有改动」禁用，用户就只能为了修容器去随便改一个字段。语义上没破例：`dry_run:true` 仍然只校验不落盘、不写 record，预览不会让文件变「已刮削」。 |
| **D36** | 打分加入**时长罚分**（≤2s/0、≤5s/-1、≤15s/-2、其余/-3），`Query.duration_ms` 由读取到的音频时长填充 | 只有标题/歌手/专辑三档粗打分，抓不住「同名不同版本」：同一首 `She` 的候选里混着 91s 片段与 277s 伴奏，字段全对就 4 分，strict 直接采纳写错。时长是唯一可用的硬证据，且无需新增请求（`tags.audio.duration_ms` 已经有了）。做成**罚分**而不是加分，是为了让缺时长的源（acoustid/部分平台）不被系统性压分 —— 没有证据不等于错。
| **D13** | 不启用 gzip，不做 CORS | 前置代理同源转发；JSON 响应很小，封面走图片缓存 |
| **D14** | 数字字段接受 `"3/12"` 并拆成 number+total | 兼容 ID3 常见写法，同时保持 API 类型干净 |
| **D15** | `language_detected` 显式标注 | 旧实现把推断值写进 `language` 字段，用户无法区分是文件真实值还是推断值 |
| **D16** | **不引入 ffmpeg/ffprobe**，不设兜底引擎 | 版本演进：最初为保住 wma 写能力做了双引擎；确认自用曲库无 wma/tta 后取消。代价：将来真遇到这类文件只能手写 APEv2/ASF 解析，或另做一个独立的 `mtw-convert` 小工具（不动主服务）。好处：单二进制、无子进程重封装、无“等量临时空间”风险。 |
| **D17** | `GET /meta` 不返回 `library_root` 本身，只返回 `root_label` | D2 要求“任何响应不得出现宿主机绝对路径”，而原设计里有个 `library_root_display` 字段会直接把 `/media/music` 吐给前端。改为可配的展示名。 |
| **D18** | 扩展名能力一律以 `/meta` 的 `allow_ext` 为准，前端不硬编码 | 旧前后端各有一份白名单（`ALLOW_TYPE` 15 种 vs `batch_update_id3` 内部硬编码 14 种、漏了 wmv），已经不一致。能力矩阵只由后端一处定义；当前无只读格式，所以不再保留 `writable_ext` / `readonly_ext` 两组字段。 |
| **D19** | **APEv2 必须用专用 `ApeTag`；其余容器用通用 `Tag` 层即可** | 实测细化：① 通用层 `Tag` + `push` 在 Vorbis/ID3v2/Mp4Ilst 上多值、封面全部正常（8 容器回环测试通过）；② 只有 APEv2 例外 —— 通用层写入会丢多值、丢封面，改用 `ApeTag` 直写（`Cover Art (Front)` 手工二进制项）后正常。③ `ItemKey` 映射不覆盖的键（如 APE 的 `MUSICBRAINZ_ALBUMTYPE`）只有专用类型能写。 |
| **D25** | 批量写标签时 `patch` 以**原始 JSON** 存进作业，worker 里再反序列化 | 三态语义依赖「字段缺省」与「字段为 null」的区别。若先把 `TagPatch` 序列化再反序列化，`Keep` 与 `Clear` 都会变成 `null`，异步模式就会把"不改"变成"清空"——这是会造成数据丢失的隐性 bug。 |
| **D26** | `tidy` 的 `dry_run` 默认 `true`；冲突默认 `suffix`，`fail` 时回滚 | 移动是不可逆操作（同磁盘 rename 没有回收站）。默认只预览；`fail` 策略会按逆序 rename 回滚，并在 `moves` 里标 `rolled_back`。 |
| **D23** | 作业队列**只在进程内**，不跨重启；启动时把 `queued`/`running` 作业标记为 `failed` | 自用单进程，为「跨重启续跑」引入持久化队列与幂等重放的成本远高于收益。但**必须**在启动时兜底改写状态，否则 UI 会永远显示"运行中"且 `GET /jobs/{id}/events` 没有事件源（实测确实会卡住）。 |
| **D24** | `record` 以相对路径为主键；`missing` 在 `GET /records` 时**实时计算**，不删记录 | 与 D5 一致：GET 不得有副作用。文件改名/删除后记录保留，由 `missing=true` 提示，用户可自行清理。 |
| **D21** | 写入封面前统一规整为 **jpeg/png**（webp/gif/bmp 一律转 jpeg，长边 > 2048 缩到 2048） | 咪咕的封面是 `.webp`（实测 800×800），直接嵌进 FLAC/ID3 很多播放器不认。用 `image` crate 解码后重编码为 jpeg q=92 再写入；已经是 jpeg/png 且不超限的**原样透传**，不做二次压缩。 |
| **D22** | 音源失败原因**必须透传**给调用方 | 网易云风控会回 `code:-462`（`verifyType:40`，`encrypt-pages` 人机验证），明文接口则可能返回「200 但 songs 为空」。实现上 weapi 失败会回退明文，但两条路都空时要把 weapi 的原始错误（含 -462）作为 `sources[].ok=false` 的 `error` 上报，而不是报「搜到 0 首」——否则用户无法区分「风控」和「真没这首歌」。**2026-12 补充**：`-462` 不是逐请求抽签，也不是时间窗封禁，而是**按 IP 成波出现**（波内几乎全挂、波间几乎全过，持续 1~5 分钟）。所以不再做 1.2s 限速+不回头的调用，改为 600ms 限速 + weapi 重试 1 次 + 明文两条查询串各试 1 次；重试只是为了接上「波刚好结束」那几秒，不要堆成请求轰炸（密集请求会把波拉长）。 |
| **D20** | 每字段一个 canonical 键，禁止双写（见 §7.4） | 实测早期版本同时写了 `LYRICS`+`UNSYNCEDLYRICS`、`DATE`+`YEAR`，导致播放器里出现两份歌词、两个年份。 |

---

## 12. 附：一个完整的读写往返示例

```bash
# 1) 浏览
curl 'localhost:8080/api/v1/fs/list?path=/music/周杰伦/魔杰座&sort=name'

# 2) 读标签
curl 'localhost:8080/api/v1/tags?path=/music/周杰伦/魔杰座/稻香.flac'

# 3) 搜候选（单源）
curl -X POST localhost:8080/api/v1/lookup -H 'content-type: application/json' -d '{
  "query": {"title":"稻香","artist":"周杰伦"},
  "sources": ["netease","qmusic"], "mode":"single"
}'

# 4) 拉歌词
curl 'localhost:8080/api/v1/lyric?source=netease&id=185809'

# 5) 预览写入（不落盘）
curl -X PUT 'localhost:8080/api/v1/tags' -H 'content-type: application/json' -d '{
  "path":"/music/周杰伦/魔杰座/稻香.flac",
  "patch":{"title":"稻香","artist":["周杰伦"],"album":"魔杰座","year":2008,
           "track_number":"1/10","lyrics":"[00:00.00]..."},
  "cover":{"kind":"url","url":"https://p1.music.126.net/xxx.jpg"},
  "rename":false, "dry_run":true
}'

# 6) 真正写入
curl -X PUT 'localhost:8080/api/v1/tags' ... -d '{ ..., "dry_run": false }'

# 7) 批量刮削（异步）+ 订阅进度
curl -X POST localhost:8080/api/v1/autotag/jobs -d '{"paths":["/music/inbox"],"sources":["netease","migu"],"mode":"strict"}'
curl -N localhost:8080/api/v1/jobs/j_01HXY/events
```
