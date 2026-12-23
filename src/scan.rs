//! 文件遍历：ignore::WalkBuilder + 三层排除规则 + 轻量元数据收集。
//!
//! 规则优先级（高到低）：
//!   1. 精确排除活动 DB 及其 -wal/-shm
//!   2. `--include` / docrake.exclude 中的 `!` 强制包含（glob）
//!   3. 内置目录名排除 + `--exclude` + docrake.exclude 中的排除模式（glob）

use crate::config::{default_exclude_dirs, ext_of, is_default_ext, normalize_path};
use crate::model::ScannedFile;
use anyhow::Result;
use globset::{Glob, GlobSet, GlobSetBuilder};
use ignore::WalkBuilder;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub exts: Vec<String>,
    pub excludes: Vec<String>,
    /// 强制包含模式（glob，来自 --include 与排除文件中的 `!` 行）
    pub includes: Vec<String>,
    /// 排除 glob 模式（来自排除文件中的非 `!` 行）
    pub exclude_globs: Vec<String>,
    pub max_size: u64,
    pub hidden: bool,
    /// 活动 DB 的绝对路径（去掉 -wal/-shm 后），按精确路径排除，防自索引。
    pub db_exclude: HashSet<String>,
}

fn mtime_secs(p: &Path) -> f64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// 为白名单模式生成所有祖先前缀，使 filter_entry 能穿过被内置排除的上级目录。
/// 例如 `**/AppData/笔记/**` → 额外放行 `**/AppData`、`**/AppData/笔记`。
fn expand_whitelist_patterns(pat: &str) -> Vec<String> {
    let mut out = vec![pat.to_string()];
    let parts: Vec<&str> = pat.split('/').collect();
    for i in 1..parts.len() {
        let prefix = parts[..i].join("/");
        if !prefix.is_empty() && prefix != "**" && !prefix.ends_with("/**") {
            out.push(prefix);
        }
    }
    out
}

fn build_globset(patterns: &[String]) -> Option<GlobSet> {
    if patterns.is_empty() {
        return None;
    }
    let mut b = GlobSetBuilder::new();
    let mut any = false;
    for p in patterns {
        match Glob::new(p) {
            Ok(g) => {
                b.add(g);
                any = true;
            }
            Err(e) => eprintln!("[WARN] 无效 glob 模式 {}: {}", p, e),
        }
    }
    if any { b.build().ok() } else { None }
}

/// 同时尝试绝对路径与相对 root 的路径，提高 glob 命中率。
fn glob_matches(gs: &GlobSet, path: &Path, root: &Path) -> bool {
    let abs = normalize_path(path);
    if gs.is_match(&abs) {
        return true;
    }
    if let Ok(rel) = path.strip_prefix(root) {
        if gs.is_match(&normalize_path(rel)) {
            return true;
        }
    }
    false
}

/// 扫描多个根，返回候选文件列表（只元数据，不读内容）。
pub fn scan(roots: &[PathBuf], opts: &ScanOptions) -> Result<Vec<ScannedFile>> {
    let mut excludes = default_exclude_dirs();
    for e in &opts.excludes {
        excludes.insert(e.to_lowercase());
    }
    let excludes = Arc::new(excludes);
    let db_exclude = Arc::new(opts.db_exclude.clone());
    let ext_filter = Arc::new(
        opts.exts
            .iter()
            .map(|e| e.trim_start_matches('.').to_lowercase())
            .collect::<Vec<_>>(),
    );
    // 规范化 --include（去掉可能的 ! 前缀）
    let include_patterns: Vec<String> = opts
        .includes
        .iter()
        .map(|p| p.trim_start_matches('!').trim().to_string())
        .filter(|p| !p.is_empty())
        .flat_map(|p| expand_whitelist_patterns(&p))
        .collect();
    let whitelist = Arc::new(build_globset(&include_patterns));
    let blacklist = Arc::new(build_globset(&opts.exclude_globs));
    let max_size = opts.max_size;
    let hidden = opts.hidden;

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for root in roots {
        let excludes = Arc::clone(&excludes);
        let db_exclude = Arc::clone(&db_exclude);
        let whitelist = Arc::clone(&whitelist);
        let blacklist = Arc::clone(&blacklist);
        let root_arc = Arc::new(root.clone());

        let walker = WalkBuilder::new(root)
            .hidden(!hidden)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .follow_links(false)
            .filter_entry(move |e| {
                let path = e.path();
                let p = normalize_path(path);
                // 1. DB 精确排除最高优先级
                if db_exclude.contains(&p) {
                    return false;
                }
                // 2. 强制包含（glob 白名单，可覆盖内置目录名排除）
                if let Some(gs) = whitelist.as_ref() {
                    if glob_matches(gs, path, &root_arc) {
                        return true;
                    }
                }
                // 3. 排除 glob
                if let Some(gs) = blacklist.as_ref() {
                    if glob_matches(gs, path, &root_arc) {
                        return false;
                    }
                }
                // 4. 内置 / CLI 目录名排除（任意层级）
                let name = e.file_name().to_string_lossy().to_lowercase();
                if excludes.contains(&name) {
                    return false;
                }
                true
            })
            .build();

        for entry in walker {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };
            if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let path = entry.path();
            let ext = ext_of(path);
            if ext_filter.is_empty() {
                if !is_default_ext(&ext) {
                    continue;
                }
            } else if !ext_filter.contains(&ext) {
                continue;
            }
            let size = match entry.metadata() {
                Ok(m) => m.len(),
                Err(_) => continue,
            };
            if size > max_size {
                continue;
            }
            let norm = normalize_path(path);
            if !seen.insert(norm.clone()) {
                continue;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            out.push(ScannedFile {
                path: norm,
                name,
                ext,
                size,
                mtime: mtime_secs(path),
            });
        }
    }
    Ok(out)
}

/// 从 DB 路径构造需要排除的精确路径集合（DB 本身及其 -wal/-shm）。
pub fn db_exclude_set(db: &Path) -> HashSet<String> {
    let mut set = HashSet::new();
    let base = normalize_path(db);
    set.insert(base.clone());
    set.insert(format!("{}-wal", base));
    set.insert(format!("{}-shm", base));
    set
}
