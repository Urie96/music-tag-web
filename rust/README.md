# mtw（Rust 重写版）

`../docs/api.md` 是本目录唯一契约来源。当前实现了**标签读写引擎 + 目录浏览 + 封面服务 +
三个在线音源（网易云/咪咕/酷狗）+ 指纹识别 + 异步作业队列（SSE 进度）+ 处理记录（SQLite）**。
`docs/api.md` 的 **§3.1–§3.18 全部实现**（19 个端点，含封面 CRUD）。

## 结构

```
rust/
├── Cargo.toml                  # workspace
├── fixtures/                   # 测试素材（ffmpeg 生成，0.5s 正弦波 + 300x300 封面）
├── crates/mtw-core/            # 引擎：标签读写、路径、模板、打分、目录浏览
│   ├── src/tags/{mod,write,cover}.rs
│   ├── src/{paths,fs,template,score,model,error}.rs
│   └── tests/roundtrip.rs      # 8 种容器的写→读回环
└── crates/mtw-api/             # axum HTTP 层（bin 名 mtw）
```

## 构建 / 测试

```bash
cargo test          # 17 单元 + 5 集成（8 容器回环、三态、重命名冲突、dry-run）
cargo build --release
```

Nix 下需要 `rustc` + `cargo`（`rustc` 必须真在 PATH 上，本机当前 `cargo` 能找到 `rustc`
但 `rustc` 本身不在 PATH，直接用 `cargo` 即可）：

```nix
buildInputs = with pkgs; [ rustc cargo pkg-config ];
```

外部运行时依赖：**无**。`fpcalc` 仅在后续实现指纹识别时才需要（可选）。

## 运行

命令行参数（优先）或环境变量，二者等价：

```bash
./target/release/mtw \
  --library-root /media/music \
  --data-dir /var/lib/mtw \
  --root-label 曲库 \
  --bind 127.0.0.1:8080
# 等价于 MTW_LIBRARY_ROOT=... MTW_DATA_DIR=... ./target/release/mtw

./target/release/mtw --help
```

| 参数 | 环境变量 | 说明 |
|---|---|---|
| `--library-root` | `MTW_LIBRARY_ROOT` | 曲库根目录；**所有 API 路径都相对它** |
| `--data-dir` | `MTW_DATA_DIR` | 封面暂存、缩略图缓存、SQLite |
| `--db` | `MTW_DB` | SQLite 文件，默认 `<data-dir>/mtw.db` |
| `--bind` | `MTW_BIND` | 监听地址；不做鉴权，必须绑本地或 unix socket |
| `--root-label` | `MTW_ROOT_LABEL` | `/meta` 里展示的名字（绝不暴露真机路径） |
| `--fpcalc-path` | `MTW_FPCALC` | `fpcalc` 路径；不给则在 `PATH` 里找，找不到则指纹不可用 |

| 环境变量 | 默认 | 说明 |
|---|---|---|
| `RUST_LOG` | `info` | tracing 过滤 |

## 已实现接口

```
GET    /api/v1/meta
GET    /api/v1/fs/list?path=&sort=&order=&q=&include_unsupported=
GET    /api/v1/tags?path=
PUT    /api/v1/tags
GET    /api/v1/cover?path=&size=thumb|full
GET    /api/v1/stream?path=     试听：原始字节 + Range(206)，不转码
POST   /api/v1/covers          (multipart: file)
GET    /api/v1/covers/{id}
DELETE /api/v1/covers/{id}
POST   /api/v1/lookup          {query:{title,artist?,album?},sources,mode,limit_per_source}
GET    /api/v1/lyric?source=&id=   (id 用 Candidate.lyric_id)

POST   /api/v1/autotag/jobs    {paths,recursive?,sources?,mode?,only_empty?,write?,rename?}
GET    /api/v1/jobs?kind=&state=&page=
GET    /api/v1/jobs/{id}?items_state=failed&items_page=1
GET    /api/v1/jobs/{id}/events     (SSE: progress/item/done)
POST   /api/v1/jobs/{id}/cancel
GET    /api/v1/records?prefix=&state=&page=

PUT    /api/v1/tags/batch?async=auto|always|never   同步 ≤100 文件，超出转作业
POST   /api/v1/lookup/fingerprint  {path}
POST   /api/v1/tidy                {paths,root,group_by,dry_run,on_conflict}
```

## 批量刮削

```bash
# 建作业（目录递归、严格模式、写歌词与封面）
curl -X POST localhost:8080/api/v1/autotag/jobs -H 'content-type: application/json' -d '{
  "paths": ["/inbox"], "recursive": true,
  "sources": ["migu","kugou","netease"], "mode": "strict",
  "write": {"lyrics": true, "cover": true}
}'
# → {"job":{"id":"j_18ef...","state":"queued","progress":{"total":5,...}}}

# 跟踪进度（SSE）
curl -N localhost:8080/api/v1/jobs/j_18ef.../events

# 看失败明细 / 取消
curl 'localhost:8080/api/v1/jobs/j_18ef...?items_state=failed'
curl -X POST localhost:8080/api/v1/jobs/j_18ef.../cancel

# 处理记录（fs/list 的角标也来自这里）
curl 'localhost:8080/api/v1/records?prefix=/inbox'
```

作业在进程内跑（4 并发），**不跨重启**：启动时会把上次残留的 `queued`/`running` 作业标记为 `failed`。

## 音源现状（2026-08 实测）

| id | 搜索 | 歌词 | 说明 |
|---|---|---|---|
| `netease` | ✅ | ✅ | weapi 加密（AES-128-CBC + 裸 RSA）优先，回退明文接口；有 1.2s 自我限速 |
| `migu` | ✅ | ✅ | `MIGUM2.0` 搜索；歌词走结果里的 `lyricUrl` 直链；封面是 webp → 写入前转 jpeg |
| `kugou` | ✅ | ✅ | `complexsearch` + MD5 签名；歌词 `lyrics.kugou.com` 直接给 LRC |
| `qmusic` | ❌ | ❌ | 已下线（无 sign/cookie 时返回空列表） |

音源实现要点：**所有失败必须显式上报**（`sources[].ok=false` + 原始错误），不能把风控伪装成“没搜到”。

## 冒烟测试

```bash
mkdir -p /tmp/lib/a && cp fixtures/t.flac /tmp/lib/a/01.flac && cp fixtures/cover.jpg /tmp/lib/
MTW_LIBRARY_ROOT=/tmp/lib MTW_DATA_DIR=/tmp/mtwdata ./target/debug/mtw &

curl 'localhost:8080/api/v1/fs/list?path=/a'
curl 'localhost:8080/api/v1/tags?path=/a/01.flac'

CID=$(curl -s -X POST localhost:8080/api/v1/covers -F file=@fixtures/cover.jpg | jq -r .id)
curl -X PUT localhost:8080/api/v1/tags -H 'content-type: application/json' -d "{
  \"path\":\"/a/01.flac\",
  \"patch\":{\"title\":\"稻香\",\"artist\":[\"周杰伦\",\"杨瑞\"],\"album\":\"魔杰座\",
            \"year\":2008,\"track_number\":\"1/10\",\"lyrics\":\"[00:00.00]测试\",
            \"release_type\":\"album\",\"language\":\"中文\",\"filename\":\"\${title}\"},
  \"cover\":{\"kind\":\"upload\",\"id\":\"$CID\"},
  \"sidecar\":{\"lrc\":true,\"cover\":true},
  \"rename\":true
}"

curl -D- -o /dev/null 'localhost:8080/api/v1/cover?path=/a/稻香.flac&size=thumb'   # ETag + 304
```

## 实现要点（来自 docs/api.md §7.4/§7.5 的实测）

- **通用 `lofty::Tag` 层 + `push`**：Vorbis / ID3v2 / Mp4Ilst 的多值与封面都正常。
- **APEv2 例外**：必须用专用 `ApeTag`；封面是 `"cover.jpg\0<bytes>"` 的二进制项
  （`Cover Art (Front)`）；多值 artist 用 `/` 连接；轨道号写成 `"1/10"`。
- **WAV / AIFF** 要显式插入 ID3v2 标签（WAV 默认是 RiffInfo，AIFF 可能完全没有标签）。
- **字段单一 canonical 键**：歌词 ID3→`USLT`、其余→`LYRICS`；日期统一 `RecordingDate`
  （ID3→TDRC / Vorbis→DATE / Mp4→©day / APEv2→Year），绝不双写。
- **重命名/sidecar 取「写入前值 + 本次 patch 覆盖」**，否则同一次请求里的 `${title}` 会取到空串。
- **重命名冲突返回 409**，不覆盖任何已有文件。

## 整理文件夹

```bash
# 先预览（dry_run 默认 true）
curl -X POST localhost:8080/api/v1/tidy -H 'content-type: application/json' -d '{
  "paths": ["/inbox"], "root": "/sorted",
  "group_by": ["albumartist","album"], "on_conflict": "suffix"
}'
# 确认后再传 "dry_run": false
```

## 指纹识别

需要 `fpcalc`（Nix: `pkgs.chromaprint`）。Chromaprint 要十几秒以上音频才出指纹，短样本会报
`Empty fingerprint`（属正常）。

```bash
nix shell nixpkgs#chromaprint -c ./target/release/mtw      # 或设 MTW_FPCALC=/path/to/fpcalc
curl -X POST localhost:8080/api/v1/lookup/fingerprint -d '{"path":"/unknown/01.flac"}'
# → {"duration_ms":40000,"results":[{"source":"acoustid","title":"...","score":95}]}
```

## 试听

`GET /api/v1/stream?path=` 原样吐文件字节，支持 `Range`（206 / 416）、`Accept-Ranges: bytes`、
`Last-Modified`，64 KiB 分块流式输出（DSF 几百 MB 也不会读进内存）。**不转码**——
浏览器能解 mp3/flac/m4a/ogg/opus/wav；ape/wv/mpc/dsf/dff 接口照样能取，但浏览器放不了（D29）。

反代只需把 `Range` 透传（nginx 默认透传）；`/api/` 的 `proxy_buffering off` 同时利好 SSE 与流式。

## 数据

`<MTW_DATA_DIR>/mtw.db`（SQLite，WAL）存三张表：`record`（每文件最近结果）、`job`、`job_item`。
可用 `MTW_DB` 指定其它位置。删掉它只丢历史，不影响曲库文件。

## 下一步

后端契约已全部实现，剩下的是**前端**（Vue 3 + Vite + Tailwind + TanStack Query，见 docs/api.md §10）。
