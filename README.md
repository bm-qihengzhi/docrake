<p align="center">
  <img src="./assets/logo.png" alt="DocRake" width="160">
</p>

<h1 align="center">DocRake</h1>

<p align="center">English · <a href="README.zh-CN.md">简体中文</a></p>

**A local full-text document search engine core — 6.28 MB single-file executable, no background daemon, ready to run, CLI as API.**

Written in Rust, powered by SQLite FTS5 `trigram` inverted index. Pre-built index, millisecond full-text search, exact contiguous substring matching across Chinese, English, and other scripts (case-insensitive for English). **No daemon, no service registration, no startup entry, no ports, no network access** — copy one exe and run; it exits as soon as the command finishes, leaving no background footprint.

## Why this tool

The hard part of local full-text search (the AnyTXT experience) is not the UI — it is the **indexing engine, multi-format extraction, full-disk exclusion, incremental maintenance, and script integration**. `docrake` delivers all of that as a stable command-line core:

- **Ready to use**: index, search, and wire into scripts or scheduled jobs directly.
- **A foundation to build on**: wrap a GUI or TUI in any language (Python / PowerShell / Node / Go / C# / Rust) to build your own **AnyTXT-style local document search tool** — the frontend just calls `docrake search --json` and renders the results, while the core handles indexing, retrieval, incremental updates, and exclusion rules. It also works as a full-text search backend for knowledge bases, note-taking apps, and automation workflows.

In short: **not a closed desktop app, but a composable local full-text search kernel.**

### Use cases

| Scenario | How |
|---|---|
| Build your own AnyTXT-style desktop tool | Have the GUI/TUI call `search --json` and render `hits[].snippets` |
| Find files from scripts / automation | `docrake search "keyword" --json \| jq -r '.data.hits[].path'` |
| Add full-text search to a knowledge base | Schedule `docrake index --all-roots`, query via CLI |
| Full-disk document search | `docrake index C:\ --sync`, with 69 built-in excluded directories |

---

## 30-second integration

```bash
cargo build --release     # produces target/release/docrake.exe (6.28 MB; Rust not needed to run)
```

```python
# Python: use search as a function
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
# Shell: jq reads paths directly; discarding stderr keeps stdout clean
docrake search "API_KEY" --json 2>/dev/null | jq -r '.data.hits[].path'
```

```powershell
# Windows / PowerShell
$env = docrake search "API_KEY" --json 2>$null | ConvertFrom-Json
$env.data.hits | Select-Object path, matches
```

The database defaults to `index.db` **next to the executable**, independent of the current working directory. Override order: `-d/--db` > `DOCRAKE_DB` environment variable > exe directory default. Missing parent directories are created automatically when writing (`-d "E:\new\path\my.db"` needs no `mkdir`); read-only commands (`search`, `stats`) never create directories.

---

## Core capabilities

### 1. Millisecond multilingual full-text search, exact contiguous substrings

Type any contiguous phrase of 3+ characters to find it in document bodies — Chinese, English, or mixed. No dictionary-based word segmentation required, and no false positives from scattered characters that merely happen to appear together. English matching is case-insensitive (`API_KEY` matches `api_key`), and substring semantics apply to both languages (`key` also matches `keyboard` and `monkey`). Average **0.13 ms** on a 9,600-file benchmark, largely independent of index size.

### 2. Common office formats, zero external dependencies

Built-in extraction for Word / Excel / PPT / PDF / Markdown / plain text / common config formats. No Office, Poppler, Python, or runtime installation needed. Encoding detection (UTF-8 / GBK / Big5) and CJK PDF character-spacing issues are handled so body text is directly searchable. Code, JSON data, and logs are excluded by default to keep the index compact; enable them with a single `--ext`.

### 3. 6.28 MB single file, ready to run, no background daemon

No installer, no service, no registry writes, no startup entry. Copy the exe and go; the process exits when the command finishes. The index database lives next to the exe, so you can move both together.

### 4. Clean full-disk indexing out of the box, finely customizable

69 built-in exclusions for Windows system, cache, and development directories keep `index C:\` clean. Supports a custom exclude file, glob patterns, and `!` force-include (e.g. bring back a notes folder inside AppData).

### 5. Progressive indexing: documents first, usable immediately, gets fuller over time

Large disks do not require waiting for a full scan:

- **Documents first**: sorted by extension priority, Word / Excel / PPT / PDF / Markdown are indexed first. On a real D: drive, the first 2,000 items covered every md, docx, pdf, pptx, and xlsx file — searchable in seconds.
- **The rest fills in progressively**: remaining text/config/log files go into a pending queue processed by a short-lived background task; each search also nudges it forward.
- **Zero wait for scripts**: the background task is isolated from the caller's stdout, so scripts get their result and exit immediately.
- **Two modes**: progressive by default; `--sync` builds everything in one go, `--no-helper` disables background advancement entirely.

### 6. Incremental updates and self-healing

Re-running only processes added, modified, and deleted files (33,000+ files empty run ≈ 0.4 s). Failures are recorded and retried next time; deleted source files are removed from the index. Pair with a scheduler for long-term maintenance.

### 7. Complete script-call contract

stdout carries data only, stderr carries logs only, with a unified JSON envelope, stable exit codes, structured progress, and portable highlight markers. Any language can use it as a reliable full-text search function or as the engine behind a GUI/TUI.

---

## Command guide

There are only 5 commands; `index` and `search` cover most usage. Copy the examples below and adjust the paths.

### 1. Build an index: `index`

**First time indexing a folder** (most common)

```cmd
docrake index "D:\My Documents"
```

Documents are indexed first (usable in seconds); the rest fills in progressively in the background. The index database is created automatically as `index.db` next to the exe — no need to specify it.

**Re-run the exact same command after adding, editing, or deleting files**

```cmd
docrake index "D:\My Documents"
```

No extra flags needed: it compares modification times, processes only changed files, skips unchanged ones, and never duplicates work.

**Build everything in one shot, no background task**

```cmd
docrake index "D:\My Documents" --sync
```

The command runs until everything is done, showing real percentage progress. Useful when you want a complete index before querying.

**Index an entire drive**

```cmd
docrake index D:\ --sync
```

Windows system directories, program folders, caches, and development artifacts are excluded automatically. Multiple roots are supported:

```cmd
docrake index "D:\Documents" "E:\Archive" --sync
```

**Index only certain file types**

```cmd
docrake index "D:\Documents" --ext docx,pdf,md,txt --sync
```

Code, JSON, and logs are excluded by default. To search them, include them explicitly:

```cmd
docrake index "D:\Projects" --ext json,py,ts,tsx --sync
```

**Exclude a directory temporarily / preview the plan first**

```cmd
docrake index "D:\" --exclude Backup,OldData --dry-run
```

`--dry-run` reports what would be processed without writing anything.

**For scheduled jobs: refresh all previously indexed roots**

```cmd
docrake index --all-roots
```

Add this to Windows Task Scheduler (e.g. nightly) to keep the index up to date with no daemon.

**`index` flags**

| Flag | Purpose |
|---|---|
| `--sync` | Run to completion before returning; no batching, no background task |
| `--full` | Force full re-index (ignore modification times) |
| `--all-roots` | Refresh all registered roots (for schedulers) |
| `--ext docx,pdf` | Restrict to these extensions, comma-separated |
| `--exclude DIR` | Exclude additional directory names, comma-separated |
| `--include GLOB` | Force-include matching paths, overriding built-in exclusions |
| `--jobs 4` / `--batch 200` | Extraction threads / records per commit (rarely need changing) |
| `--max-size 52428800` | Skip files larger than this (default 50 MB) |
| `--hidden` | Include hidden files and directories |
| `--dry-run` | Show the plan without writing to the database |
| `--no-helper` | Disable progressive background indexing |

---

### 2. Search documents: `search`

**Basic search**

```cmd
docrake search "API_KEY"
```

Enter a phrase that appears in the document body (3+ characters recommended). Results show the file path, match count, and a context snippet with `[[highlighted]]` markers.

**First 5 results / page 2**

```cmd
docrake search "API_KEY" --limit 5
docrake search "API_KEY" --limit 5 --offset 5
```

**Restrict by file type / folder**

```cmd
docrake search "API_KEY" --ext docx,pdf
docrake search "API_KEY" --root "D:\Documents\ProjectA"
```

**Change sort order**

```cmd
:: most recently modified first
docrake search "API_KEY" --sort mtime
:: sort by file name
docrake search "API_KEY" --sort name
```

**Browse all indexed documents** (no keyword, most recently modified first)

```cmd
docrake search --list --limit 20
```

**Call from scripts** (one JSON object on stdout, no progress mixed in)

```cmd
docrake search "API_KEY" --json
```

> Tip: 1–2 character queries (e.g. `API`) automatically fall back to line-by-line matching — more complete but slower than 3+ character queries, which use the inverted index and return in milliseconds.

**`search` flags**

| Flag | Purpose |
|---|---|
| `--limit N` / `--offset N` | Number of results (default 20) / skip first N (pagination) |
| `--ext docx,pdf` | Search only these extensions |
| `--root "D:\Dir"` | Search only under this path prefix |
| `--sort relevance\|mtime\|name` | Relevance (default) / modification time / file name |
| `--mode auto\|match\|like` | Auto / force inverted index / force line-by-line |
| `--snippet-chars 60` | Context radius around each match (characters) |
| `--list` | Browse the whole index without a query |
| `--json` | Emit structured JSON for scripts |

---

### 3. Status, rebuild, and clear

```cmd
:: show indexed / pending / failed counts and database size
docrake stats
:: clear and rebuild this directory
docrake rebuild "D:\My Documents"
:: delete only index records for this directory
docrake clear "D:\My Documents" --yes
:: clear the entire index database
docrake clear --all --yes
```

**`clear` and `rebuild` only touch the index database — your source files are never modified or deleted.** Because clearing is destructive, `--yes` is required explicitly; there is no interactive prompt. `clear` waits for any active helper to finish before touching the database (returns `ACTIVE_HELPER` if it doesn't stop in time), and `clear --vacuum` reclaims freed space after partial clearing.

To store the database elsewhere (default is next to the exe), add `-d` to any command:

```cmd
docrake -d "E:\Index\my.db" index "D:\My Documents" --sync
docrake -d "E:\Index\my.db" search "API_KEY"
```

The parent directory is created automatically if it doesn't exist — handy for scripts pointing `-d` at a fresh path. Read-only commands won't create directories, so a wrong `-d` still fails with "no index yet" instead of silently making empty folders.

Or set the `DOCRAKE_DB` environment variable so no command needs `-d`.

---

## Output contract (stable API)

This is the core of using the CLI as an API: **stdout carries data only, stderr carries logs only, and field names are append-only (never removed or renamed).**

### Exit codes

| Code | Meaning |
|---|---|
| `0` | Success and (for search) at least one hit |
| `1` | Search succeeded with 0 hits (not an error) |
| `2` | Error (DB missing/corrupt, invalid arguments, I/O failure) |
| `130` | Interrupted |

Non-search commands never return 1.

### JSON envelope

Every command, success or failure, writes exactly one JSON object to stdout (snake_case):

```json
{
  "ok": true,
  "command": "search",
  "version": "0.3.0",
  "data": {
    "query": "project docs",
    "strategy": "match",
    "total": 3,
    "count": 3,
    "elapsed_ms": 0.42,
    "hits": [{
      "path": "d:/docs/plan.txt",
      "name": "plan.txt",
      "ext": "txt",
      "size": 4123,
      "mtime": 1734864180.123,
      "score": -12.5,
      "matches": 4,
      "snippets": [{
        "text": "...the [[project docs]] need review...",
        "ranges": [[7, 11]]
      }]
    }],
    "partial": false,
    "warnings": []
  }
}
```

Failure: `{"ok":false,"command":"search","error":{"code":"DB_NOT_FOUND","message":"..."}}` (exit 2). Use `jq -e '.ok'` to check uniformly.

**Field conventions**

- `strategy`: `match` (3+ chars, trigram coarse filter + exact verification) / `like` (<3 chars, LIKE fallback) / `browse` (`--list`). Callers can judge result quality from this.
- `snippets[].text`: portable text with `[[...]]` highlight markers.
- `snippets[].ranges`: **UTF-8 byte** offset half-open intervals `[start, end)`; convert to character/UTF-16 offsets if needed.
- `index_progress`: present when pending items exist, e.g. `{"done":2000,"total":33523,"pending":31523}`.
- `partial`: true when candidate cap is reached (20000 for MATCH / 5000 for LIKE).
- `warnings`: degradation or anomaly notes.

### stderr: progress and logs

Indexing progress goes to stderr only, never polluting stdout: `\r` in-place refresh for TTYs, one line per update for pipes. With `--json`, stderr emits structured progress lines so scripts can distinguish "still running" from "stuck":

```json
{"event":"progress","phase":"index","done":1620,"total":2500,"pct":64.8,"failed":0,"rate":753.5,"elapsed_ms":2149.9}
```

`phase` is `scan` / `todo` / `index`. `-q` silences it. In human mode summaries also go to stderr, so `docrake search X | wc -l` counts only result lines.

---

## Progressive indexing and incremental maintenance

`docrake index` never makes you wait for a full-disk scan. It splits indexing into "usable immediately + filled in later":

1. **Scan and compare**: reads only paths, modification times, and sizes; unchanged files are skipped.
2. **Build a pending queue**: sorted by document priority — office documents and Markdown first, plain text/config next, logs and program artifacts last.
3. **First batch synchronously**: time budget of 10 s (or 2,000 files); when it returns, real documents are already searchable. Unprocessed items stay in the pending queue. A single unusually large file (e.g. an 11 MB PDF) may run past the budget because its extraction cannot be interrupted mid-way.
4. **The rest progressively**: pending items are consumed by a short-lived background task (≤ 30 s per round, no daemon, no service registration). While the original calling process is still alive, each round chains into the next if pending remains; once the caller exits, the current round finishes (≤ 30 s) and stops. A `<db>.helper.lock` PID file prevents duplicate helpers; the helper runs at reduced priority and yields between batches so foreground searches stay responsive. The `index_progress` field in search results shows completion.
5. **Automatic incremental refresh**: every `search` re-arms the helper even when the pending queue is empty. When pending is drained, the helper performs a throttled incremental scan of registered roots (at most once every 5 minutes) to pick up added, modified, and deleted files automatically — so the index stays both **fuller and fresher** with use. Permanent extraction errors are not retried by auto-refresh (explicit `index` retries them). Use `--no-helper` to disable, or `index --all-roots` to force an immediate refresh.

**For scripts**: the background task is fully isolated from the calling process, so scripts get stdout and exit immediately. For deterministic behavior, use `--sync` to build everything or `--no-helper` to disable background advancement.

**Incremental maintenance**: repeated runs only process added, modified, and deleted files; extraction failures are recorded and retried (self-healing); deleted source files are removed automatically. Combine with a scheduler for long-term maintenance, with no resident process:

```cmd
docrake index --all-roots
```

Schedule it with `schtasks` (Windows) or `cron`.

---

## Exclusion rules and configuration

Priority (high to low): **active DB exact exclusion** > `--include` / `!` force-include lines in `docrake.exclude` > 69 built-in directory names + `--exclude` + exclude globs.

Built-in exclusions cover Windows system directories, caches/sync folders, and development artifacts (`node_modules`, `.git`, `target`, `__pycache__`, etc.).

Place a `docrake.exclude` file **next to the exe** (one pattern per line, glob supported, `#` comments, `!` prefix to force-include; ancestor paths are automatically allowed):

```text
**/fredtalk/**
**/language_code/**
!**/AppData/Notes/**
```

`stats` shows a summary of the active rules.

---

## Supported formats

| Category | Default | Notes |
|---|---|---|
| Office documents | `docx docm xlsx xlsm pptx pptm pps ppsx pot potx pdf` | Pure Rust `zip + quick-xml`; PDF via patched `pdf-extract` |
| Documents / text | `txt md markdown text csv tsv html htm xml rst adoc org tex bib` | Encoding detection: UTF-8 → chardetng → lossy |
| Small config | `yaml yml toml ini cfg conf properties env editorconfig` | |
| On demand | `json jsonl py ts tsx js go rs java c cpp log` and 60+ more | `--ext json` / `--ext py,ts,tsx` |

Code, JSON data, and logs are excluded by default. OOXML branches sniff the zip magic bytes; non-zip content (e.g. gettext `.pot` templates) falls back to plain text decoding.

**Limitations**: no OCR (scanned/image PDFs have no text layer), no archives/e-books, no real-time file watching.

---

## Performance

| Scenario | Result |
|---|---|
| 9,600 files (incl. 460 docx) full index | 59.0 s (Python same-architecture prototype: 82.4 s) |
| Search avg / P95 | 0.13 / 0.14 ms |
| Incremental empty run | 0.37 s |
| `--jobs` 1 / 4 / 16 (8,128 files) | 55.34 / 54.07 / 54.64 s (writing is the bottleneck) |
| `detail=none` size (9,999 files) | 1020 MB → 443 MB (−57%) |
| Real D: drive full index | 33,607 files / 830 MB / 292 s |

To reproduce: provide a `corpus/` directory and run `cargo test --release --test bench -- --ignored --nocapture`.

## Build and test

```bash
cargo build --release
cargo test
```

`rusqlite` uses the `bundled` feature so no system SQLite is required. `third_party/pdf-extract-patched/` is a local MIT-licensed patch of `pdf-extract` 0.12.1 (fixes `ExtGState` and `GBK-EUC-H` panics), wired via `[patch.crates-io]` and required for compilation.

Schema v2 (`detail=none`) is incompatible with v1; when upgrading, run `docrake clear --all --yes` and re-index (only index files are removed, never source files).

## License

GNU General Public License v3.0 only (GPL-3.0-only) — see [LICENSE](LICENSE).

Copyright (c) 2026 DocRake contributors.

`third_party/pdf-extract-patched/` is derived from `pdf-extract` 0.12.1 (MIT), whose original copyright notice is preserved; MIT-licensed code is compatible with GPLv3 and the combined work is distributed under GPLv3.
