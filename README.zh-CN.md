<p align="center">
  <img src="./assets/logo.png" alt="DocRake" width="160">
</p>

<h1 align="center">DocRake</h1>

<p align="center"><a href="README.md">English</a> · 简体中文</p>

**本地文档全文搜索引擎内核 —— 6.28 MB 单文件 exe，不驻留后台、即开即用、CLI 即 API。**

Rust 编写，基于 SQLite FTS5 `trigram` 倒排索引。预建索引、按正文毫秒级检索、中英文等多语言连续子串精准匹配（英文大小写不敏感）。**没有守护进程、没有服务注册、没有登录项、没有端口、不联网**——下载一个 exe 就能跑，用完即退，不留任何后台负担。

### 这个工具的价值

本地全文搜索（AnyTXT 那类体验）的核心难点不在界面，而在**索引引擎、多格式提取、全盘排除、增量维护与脚本集成**。这些 `docrake` 已经全部做成一个稳定的命令行内核：

- **拿来即用**：作为 CLI 直接建索引、搜文档、接入脚本与定时任务。
- **当作底座二次开发**：用任意语言（Python / PowerShell / Node / Go / C# / Rust）包一层 GUI 或 TUI，就能构建属于你自己的**类 AnyTXT 本地文档搜索工具**——前端只管调 `docrake search --json` 渲染结果，索引、检索、增量、排除规则全由内核负责。也可以嵌进知识库、笔记软件、自动化工作流里做全文检索后端。

换句话说：**它不是一个封闭的桌面软件，而是一个可自由组合的本地全文搜索内核。**

### 适用场景

| 场景 | 用法 |
|---|---|
| 自己搭一个 AnyTXT 式桌面工具 | GUI/TUI 调用 `search --json`，把 `hits[].snippets` 渲染成结果列表 |
| 脚本/自动化里找文件 | `docrake search "关键词" --json \| jq -r '.data.hits[].path'` |
| 给知识库/笔记系统加全文检索 | 定时跑 `docrake index --all-roots`，查询走 CLI |
| 全盘文档检索 | `docrake index C:\ --sync`，内置 69 个排除目录 |

---

## 30 秒集成

```bash
cargo build --release     # 产物 target/release/docrake.exe（6.28 MB，运行无需 Rust）
```

```python
# Python：把搜索当作函数用
import subprocess, json

def search(q, limit=20):
    p = subprocess.run(
        ["docrake", "search", q, "--json", "--limit", str(limit)],
        capture_output=True, text=True, encoding="utf-8"
    )
    env = json.loads(p.stdout)
    return env["data"]["hits"] if env["ok"] else []
```

```bash
# Shell：jq 直取路径，stderr 丢弃即可保证 stdout 纯净
docrake search "密钥存储" --json 2>/dev/null | jq -r '.data.hits[].path'
```

```powershell
# Windows / PowerShell
$env = docrake search "密钥存储" --json 2>$null | ConvertFrom-Json
$env.data.hits | Select-Object path, matches
```

数据库默认位于 **exe 同目录的 `index.db`**，与 CWD 无关。覆盖顺序：`-d/--db` > `DOCRAKE_DB` > exe 同目录默认。写库时若父目录不存在会自动创建（`-d "E:\新路径\my.db"` 无需先 `mkdir`）；只读命令（`search`、`stats`）不会创建目录。

---

## 核心能力

### 1. 多语言全文搜索，毫秒级、按连续子串精准命中

中英文及混合文本都能搜：输入任意 3 个字符以上的连续片段即可命中正文，不依赖分词词典，也不会把"字凑齐了但没连在一起"的文件误报为命中。英文大小写不敏感（`API_KEY` 能搜到 `api_key`）；中英文统一采用子串语义，搜 `key` 也会命中 `keyboard` 和 `monkey`。9600 文件基准搜索平均 **0.13 ms**，搜索耗时与库大小几乎无关。

### 2. 覆盖常用办公文档，零外部依赖

内置提取 Word / Excel / PPT / PDF / Markdown / 纯文本 / 常用配置等格式，无需安装 Office、Poppler、Python 或任何运行时。自动探测 UTF-8 / GBK / Big5 等编码，并处理中文 PDF 的编码与字距问题，中英文正文都能直接搜出。默认跳过代码、JSON 数据与日志，让索引库保持精简；需要时一条 `--ext` 即可开启。

### 3. 单文件 6.28 MB，即开即用，不驻留后台

不需要安装、不需要启动服务、不写注册表、不开机自启。拷贝 exe 即用，命令结束进程即退出，不留任何后台负担。索引库默认放在 exe 同目录，走到哪儿带到哪儿。

### 4. 全盘索引默认干净，且可精细定制

内置 69 个 Windows 系统、缓存与开发目录排除规则，直接 `index C:\` 也不会把系统文件和依赖目录扫进来。支持自定义排除文件、glob 通配与 `!` 强制包含（例如把 AppData 里的笔记目录单独加回来）。

### 5. 渐进式建立索引：文档优先、立即可用、越用越全

面对全盘数万文件，不必等全部建完才能搜：

- **首批优先索引文档**：按扩展名优先级排序，最先处理 Word / Excel / PPT / PDF / Markdown 等真正的文档。真实 D 盘验证，首批 2000 个即覆盖全部 md、docx、pdf、pptx、xlsx，十几秒后就能正常搜索。
- **剩余后台渐进补齐**：海量 txt / 配置 / 日志进入待办队列，由短命后台任务在空闲时自动消化；每次搜索也会顺手推进一点，越用越全。
- **脚本调用零等待**：后台任务不占用调用进程的标准输出，脚本拿到结果即退出，不会被索引拖慢。
- **两种模式自由切换**：默认渐进；想一次性建完用 `--sync`，想完全关闭后台推进用 `--no-helper`。

### 6. 增量更新与自动自愈

重复运行只处理新增、修改和删除的文件，未变文件秒级跳过（3.3 万文件空跑约 0.4 秒）。损坏文件自动记录并下次重试，删除的源文件自动从索引移除。配合系统定时任务即可长期免维护。

### 7. 完整的脚本调用能力

stdout 只出数据、stderr 只出日志，统一 JSON 信封、稳定退出码、结构化进度与命中片段高亮标记。任何语言都能把它当作一个可靠的全文检索函数使用，也能作为 GUI / TUI 的搜索引擎内核。

---

## 命令使用指南

`docrake` 一共只有 5 个命令，记住 `index` 和 `search` 两个就能用起来。下面按实际场景给出完整命令，直接复制改路径即可。

### 一、建立索引：`index`

**第一次索引一个文件夹**（最常用）

```cmd
docrake index "D:\我的文档"
```

先看文档优先的第一批（十几秒即可搜），剩下的文本在后台慢慢补齐。索引库自动生成在 exe 同目录的 `index.db`，不用指定。

**以后新增、修改或删除了文件，重跑同一条命令即可**

```cmd
docrake index "D:\我的文档"
```

不需要加任何参数，它会自动对比修改时间，只处理变动的文件（没变的一秒跳过），也不会重复索引。

**想一次性全部建完，不分批**

```cmd
docrake index "D:\我的文档" --sync
```

命令会一直运行到全部完成才返回，期间显示真实百分比进度。适合心情想一次到位、或脚本里需要先建完再查的场景。

**索引整个硬盘**

```cmd
docrake index D:\ --sync
```

内置排除 Windows 系统目录、程序目录、缓存和开发产物，不用手动列排除项。也可以一次索引多个位置：

```cmd
docrake index "D:\文档" "E:\资料" --sync
```

**只索引某些文件类型**

```cmd
docrake index "D:\文档" --ext docx,pdf,md,txt --sync
```

默认会跳过代码、JSON 和日志。如果确实想搜这些，显式加进去即可：

```cmd
docrake index "D:\项目" --ext json,py,ts,tsx --sync
```

**临时排除某个目录 / 先看会处理多少文件**

```cmd
docrake index "D:\" --exclude 备份,旧数据 --dry-run
```

`--dry-run` 只统计不写库，用来先确认范围对不对。

**给定时任务用：刷新所有已索引过的目录**

```cmd
docrake index --all-roots
```

把这条加进 Windows 任务计划程序（比如每天凌晨跑一次），索引就会自动保持最新，全程不需要后台常驻。

**`index` 参数速查**

| 参数 | 作用 |
|---|---|
| `--sync` | 同步跑完再返回，不分批、不派后台任务 |
| `--full` | 强制全部重新索引（忽略修改时间） |
| `--all-roots` | 刷新之前索引过的所有目录（定时任务用） |
| `--ext docx,pdf` | 只索引指定格式，逗号分隔 |
| `--exclude 目录名` | 额外排除某个目录名，逗号分隔 |
| `--include glob` | 强制包含匹配的路径，可覆盖内置排除 |
| `--jobs 4` / `--batch 200` | 提取线程数 / 每批写库条数，一般不用改 |
| `--max-size 52428800` | 超过这个大小的文件跳过（默认 50 MB） |
| `--hidden` | 连隐藏文件一起索引 |
| `--dry-run` | 只统计计划，不真正写库 |
| `--no-helper` | 关闭后台渐进补齐 |

---

### 二、搜索文档：`search`

**基本搜索**

```cmd
docrake search "密钥存储"
```

输入文档里出现的一段文字（建议 3 个字以上），结果会列出文件路径、命中次数和带 `[[高亮]]` 的上下文片段。

**只看前 5 条 / 看第 2 页**

```cmd
docrake search "密钥存储" --limit 5
docrake search "密钥存储" --limit 5 --offset 5
```

**只在某类文件里找 / 只在某个目录里找**

```cmd
docrake search "密钥存储" --ext docx,pdf
docrake search "密钥存储" --root "D:\我的文档\项目A"
```

**换个排序方式**

```cmd
:: 最近修改的排前面
docrake search "密钥存储" --sort mtime
:: 按文件名排序
docrake search "密钥存储" --sort name
```

**浏览全部已索引文档**（不输关键词，按最近修改排列）

```cmd
docrake search --list --limit 20
```

**给脚本调用**（只输出一行 JSON，进度和日志不会混进来）

```cmd
docrake search "密钥存储" --json
```

> 小提示：搜 1~2 个字（如"密钥"）会自动改用逐行匹配，结果更全但比 3 字以上慢一些；3 字以上走倒排索引，毫秒级出结果。

**`search` 参数速查**

| 参数 | 作用 |
|---|---|
| `--limit N` / `--offset N` | 返回条数（默认 20）/ 跳过前 N 条（翻页） |
| `--ext docx,pdf` | 只在指定格式里搜 |
| `--root "D:\目录"` | 只在该目录前缀下搜 |
| `--sort relevance\|mtime\|name` | 按相关度（默认）/ 修改时间 / 文件名排序 |
| `--mode auto\|match\|like` | 自动选择 / 强制倒排 / 强制逐行匹配 |
| `--snippet-chars 60` | 命中片段上下文半径（字符数） |
| `--list` | 不输关键词，浏览全库 |
| `--json` | 输出结构化 JSON，供脚本解析 |

---

### 三、查看状态、重建与清理

```cmd
:: 看已索引多少文档、待办多少、失败多少、库多大
docrake stats
:: 清空并重建这个目录
docrake rebuild "D:\我的文档"
:: 只删这个目录的索引记录
docrake clear "D:\我的文档" --yes
:: 清空整个索引库
docrake clear --all --yes
```

**`clear` 和 `rebuild` 只操作索引数据库，永远不会删除或修改你的源文件。** 因为清库是破坏性操作，必须显式带 `--yes` 确认，不会弹窗也不会误触。`clear` 会先等待活跃的后台 helper 结束再操作数据库（超时则返回 `ACTIVE_HELPER` 安全拒绝）；部分清除时加 `--vacuum` 可回收释放的空间。

想换数据库位置（默认在 exe 同目录）时，任意命令前加 `-d` 即可：

```cmd
docrake -d "E:\索引\my.db" index "D:\我的文档" --sync
docrake -d "E:\索引\my.db" search "密钥存储"
```

父目录不存在时会自动创建，脚本里指定任意新的 `-d` 路径都不用先建目录。只读命令不会创建目录，因此 `-d` 写错时仍会报"尚未建立索引"，不会悄悄产生空文件夹。

也可以设置环境变量 `DOCRAKE_DB`，以后所有命令都不用带 `-d`。

---

## 输出协议（稳定契约）

这是本工具作为 API 的核心：**stdout 只出数据，stderr 只出日志，字段名只增不改（append-only）**。

### 退出码

| 码 | 含义 |
|---|---|
| `0` | 成功且（search）有命中 |
| `1` | search 成功但 0 命中（非错误） |
| `2` | 错误（DB 不存在/损坏、参数非法、I/O 失败） |
| `130` | 被中断 |

非 search 命令不返回 1。

### JSON 信封

所有命令、成功失败都恰好向 stdout 写一个对象（snake_case）：

```json
{
  "ok": true,
  "command": "search",
  "version": "0.3.0",
  "data": {
    "query": "项目文档",
    "strategy": "match",
    "total": 3,
    "count": 3,
    "elapsed_ms": 0.42,
    "hits": [{
      "path": "d:/docs/项目计划.txt",
      "name": "项目计划.txt",
      "ext": "txt",
      "size": 4123,
      "mtime": 1734864180.123,
      "score": -12.5,
      "matches": 4,
      "snippets": [{
        "text": "…本阶段的[[项目文档]]需要评审…",
        "ranges": [[7, 11]]
      }]
    }],
    "partial": false,
    "warnings": []
  }
}
```

失败：`{"ok":false,"command":"search","error":{"code":"DB_NOT_FOUND","message":"..."}}`（exit 2）。用 `jq -e '.ok'` 统一判断。

**字段约定**

- `strategy`：`match`（≥3 字，trigram 粗筛 + 精确校验）/ `like`（<3 字，LIKE 兜底）/ `browse`（`--list`）。调用方可据此判断结果质量。
- `snippets[].text`：带 `[[...]]` 高亮标记的可移植文本。
- `snippets[].ranges`：**UTF-8 字节**偏移半开区间 `[start, end)`；按字符/UTF-16 定位需自行转换。
- `index_progress`：待办非空时出现，形如 `{"done":2000,"total":33523,"pending":31523}`。
- `partial`：MATCH 候选触顶 20000 / LIKE 触顶 5000 时为 true。
- `warnings`：降级或异常提示。

### stderr：进度与日志

`index` 进度只写 stderr，永不污染 stdout：TTY 用 `\r` 原地刷新，非 TTY 每行一条；`--json` 时输出结构化进度行，供脚本区分"仍在运行"和"卡死"：

```json
{"event":"progress","phase":"index","done":1620,"total":2500,"pct":64.8,"failed":0,"rate":753.5,"elapsed_ms":2149.9}
```

`phase` 取值 `scan` / `todo` / `index`。`-q` 静默。人类模式下汇总也走 stderr，因此 `docrake search X | wc -l` 只数结果行。

---

## 渐进式索引与增量维护

`docrake index` 不会让用户干等全盘扫完，而是把建索引拆成"立刻可用 + 后台补齐"两步：

1. **扫描与比对**：只读取路径、修改时间和大小，未变文件直接跳过。
2. **生成待办队列**：按文档优先级排序——办公文档与 Markdown 最前，普通文本/配置其次，日志等程序产物最后。
3. **首批同步完成**：时间预算 10 秒（或 2000 个文件），返回时真正的文档已经全部可搜，未处理完的仍留在待办队列。若遇到单个超大文件（如 11 MB 的 PDF），其提取过程不可中断，可能略微超出预算。
4. **剩余渐进消化**：待办由短命后台任务自动推进（单轮最多 30 秒，不常驻、不注册服务）。原始主进程存活期间，每轮结束若待办未清空会链式拉起下一轮；主进程退出后，当前轮跑完最多 30 秒即停止。通过 `<db>.helper.lock` 进程锁防止重复派生，helper 以降低优先级运行并在每批提交后短暂让路，不抢前台搜索。搜索结果的 `index_progress` 字段会显示当前完成度。
5. **自动增量刷新**：即使待办已清空，每次 `search` 也会尝试拉起 helper；待办为空时按 **5 分钟节流**对已注册根做一次增量扫描，自动发现新增、修改与删除的文件，越用越全、也越用越新。自动刷新不重试永久提取错误（由显式 `index` 重试）。用 `--no-helper` 可关闭，用 `index --all-roots` 可立即强制刷新。

**对脚本的意义**：后台任务与调用进程完全隔离，脚本立即拿到 stdout 并退出，不会被索引拖住；如需确定性行为，`--sync` 一次建完，`--no-helper` 彻底关闭后台推进。

**增量维护**：重复运行只处理新增、修改、删除的文件；提取失败会记录并在下次重试（自愈）；已删除的源文件自动从索引移除。配合系统定时任务即可长期免维护，无需任何常驻进程：

```cmd
docrake index --all-roots
```

交给 `schtasks`（Windows）或 `cron` 调度即可。

---

## 排除规则与配置

优先级：**活动 DB 精确排除** > `--include` / `docrake.exclude` 的 `!` 强制包含 > 内置 69 个目录名排除 + `--exclude` + 排除 glob。

内置排除覆盖 Windows 系统目录、缓存/同步盘、开发产物（`node_modules`、`.git`、`target`、`__pycache__` 等）。

在 **exe 同目录**放 `docrake.exclude`（每行一条，支持 glob，`#` 注释，`!` 强制包含，自动放行祖先路径）：

```text
**/fredtalk/**
**/language_code/**
!**/AppData/笔记/**
```

`stats` 显示当前规则摘要。

---

## 支持格式

| 类别 | 默认 | 说明 |
|---|---|---|
| 办公文档 | `docx docm xlsx xlsm pptx pptm pps ppsx pot potx pdf` | 纯 Rust `zip + quick-xml`；PDF 用打补丁的 `pdf-extract` |
| 文档/文本 | `txt md markdown text csv tsv html htm xml rst adoc org tex bib` | 编码探测 UTF-8 → chardetng → lossy |
| 小配置 | `yaml yml toml ini cfg conf properties env editorconfig` | |
| 按需开启 | `json jsonl py ts tsx js go rs java c cpp log` 等 60+ | `--ext json` / `--ext py,ts,tsx` |

默认不索引代码、JSON 数据与日志。OOXML 按 zip 魔术字节嗅探，非 zip 内容（如 gettext `.pot` 模板）自动回退纯文本解码。

**限制**：无 OCR（扫描件/图片型 PDF 无文本层）、无压缩包/电子书、无实时监听。

---

## 性能

| 场景 | 结果 |
|---|---|
| 9600 文件（含 460 docx）全量索引 | 59.0 s（Python 同架构 82.4 s） |
| 搜索 avg / P95 | 0.13 / 0.14 ms |
| 增量空跑 | 0.37 s |
| `--jobs` 1 / 4 / 16（8128 文件） | 55.34 / 54.07 / 54.64 s（写库是瓶颈） |
| `detail=none` 体积（9999 文件） | 1020 MB → 443 MB（−57%） |
| 真实 D 盘全量 | 33607 文件 / 830 MB / 292 s |

复现基准：自备语料目录 `corpus/`，运行 `cargo test --release --test bench -- --ignored --nocapture`。

## 构建与测试

```bash
cargo build --release
cargo test
```

`rusqlite` 使用 `bundled` 特性，无需系统 SQLite；`third_party/pdf-extract-patched/` 是 `pdf-extract` 0.12.1 的本地补丁（修复 `ExtGState` 与 `GBK-EUC-H` panic），经 `[patch.crates-io]` 引入，属正常编译依赖。

schema v2（`detail=none`）与 v1 不兼容；升级时 `docrake clear --all --yes` 清旧库重建（只删索引文件，不碰源文件）。

## 许可证

GNU 通用公共许可证第 3 版（GPL-3.0-only）—— 见 [LICENSE](LICENSE)。

版权所有 (c) 2026 DocRake contributors。

其中 `third_party/pdf-extract-patched/` 衍生自 MIT 许可的 `pdf-extract` 0.12.1，保留其原始版权声明；MIT 代码与 GPLv3 兼容，合并后的作品按 GPLv3 分发。
