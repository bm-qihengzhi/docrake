use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const DEFAULT_DB_NAME: &str = "index.db";
pub const EXCLUDE_FILE_NAME: &str = "docrake.exclude";
pub const DEFAULT_BATCH: usize = 200;
pub const DEFAULT_MAX_SIZE: u64 = 50 * 1024 * 1024;
pub const MAX_TEXT_CHARS: usize = 1_000_000;
pub const SCHEMA_VERSION: &str = "2"; // v2: FTS5 detail=none（需重建索引）
/// 首次 index 同步推进的时间/数量上限，其余交给短命 helper 渐进消化。
pub const FIRST_BATCH_SECS: u64 = 10;
pub const FIRST_BATCH_DOCS: usize = 2000;
/// helper 单次运行时长（秒）：主进程退出后继续存活 30 秒
pub const HELPER_BUDGET_SECS: u64 = 30;
/// search 触发自动增量扫描的最小间隔（秒），避免高频搜索反复全盘扫描
pub const INCREMENTAL_SCAN_INTERVAL_SECS: u64 = 300;

/// 默认索引的纯文本 / 配置扩展名（不含代码与大体积数据文件）。
/// json/jsonl 体积大且多为程序数据，默认排除，需要时 --ext json 显式开启。
pub const DEFAULT_TEXT_EXTS: &[&str] = &[
    "txt", "md", "markdown", "text", "csv", "tsv",
    "yaml", "yml", "toml", "ini", "cfg", "conf",
    "properties", "env", "xml", "html", "htm", "tex", "bib",
    "rst", "adoc", "org", "editorconfig",
];

/// 代码 / 脚本 / 程序数据扩展名（默认不索引，--ext 可显式开启）。
pub const CODE_EXTS: &[&str] = &[
    "log", "json", "jsonl",
    "css", "scss", "js", "jsx", "mjs", "cjs", "ts", "tsx", "py", "pyw",
    "sh", "bash", "zsh", "bat", "cmd", "ps1", "sql", "java", "c", "h",
    "cpp", "hpp", "cc", "go", "rs", "rb", "php", "lua", "swift", "kt",
    "kts", "scala", "groovy", "r", "dart", "vue", "svelte",
    "patch", "diff", "gitignore", "dockerignore",
];


/// 办公文档扩展名。
pub const DOC_EXTS: &[&str] = &[
    "docx", "docm", "xlsx", "xlsm", "pptx", "pptm", "pps", "ppsx", "pot", "potx", "pdf",
];

/// Windows 全盘索引默认排除的目录名（任意层级匹配，小写）。
pub fn default_exclude_dirs() -> HashSet<String> {
    [
        // 系统级
        "windows", "program files", "program files (x86)", "programdata",
        "$recycle.bin", "system volume information", "recovery", "boot", "efi",
        "perflogs", "msocache", "documents and settings", "windows.old",
        "system32", "syswow64",
        // 用户目录缓存 / 同步盘
        "appdata", "temp", "tmp", "$temp", ".cache", "cache", "caches",
        "onedrive", "百度网盘", "baidusyncdisk", "坚果云", "dropbox",
        ".nuget", "nuget", ".cargo", ".rustup", ".gradle", ".m2",
        "npm-cache", "pnpm-store", "yarn-cache",
        // 项目 / 开发产物
        ".git", ".svn", ".hg", "node_modules", "target", "dist", "build", "out", "obj",
        "__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache",
        ".venv", "venv", "env", ".idea", ".vscode", ".vs", "cmakefiles",
        ".next", ".nuxt", ".svelte-kit", ".turbo", ".parcel-cache",
        ".codex", ".codex_tmp", ".codex_work", ".codex_runtimes", ".hermes",
        ".trash", ".trashes", ".thumbnails",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// 读取 exe 同目录的排除规则文件（每行一条，支持 glob，前缀 `!` 表示强制包含）。
/// 忽略空行与 `#` 注释。文件不存在返回空。
pub fn load_exclude_file() -> Vec<String> {
    let path = match std::env::current_exe() {
        Ok(e) => e.parent().map(|d| d.join(EXCLUDE_FILE_NAME)),
        Err(_) => None,
    };
    let Some(path) = path else { return Vec::new() };
    let Ok(content) = std::fs::read_to_string(&path) else { return Vec::new() };
    content
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|s| s.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_docs_first() {
        assert!(!is_default_ext("log"));
        assert!(is_supported("log"));
        assert_eq!(ext_priority("docx"), 0);
        assert_eq!(ext_priority("pdf"), 0);
        assert_eq!(ext_priority("md"), 0);
        assert_eq!(ext_priority("txt"), 1);
        assert_eq!(ext_priority("yaml"), 1);
        assert_eq!(ext_priority("log"), 2);
    }
}

/// 排除规则摘要（供 stats 展示）。
pub fn exclude_summary(cli_excludes: &[String], cli_includes: &[String], file_rules: &[String]) -> String {
    format!(
        "builtin={} file={} cli_exclude={} cli_include={}",
        default_exclude_dirs().len(),
        file_rules.len(),
        cli_excludes.len(),
        cli_includes.len()
    )
}

/// 提取层能否处理该扩展名（含代码，供 --ext 与 extract 使用）。
pub fn is_text_ext(ext: &str) -> bool {
    DEFAULT_TEXT_EXTS.contains(&ext) || CODE_EXTS.contains(&ext)
}

pub fn is_doc_ext(ext: &str) -> bool {
    DOC_EXTS.contains(&ext)
}

pub fn is_supported(ext: &str) -> bool {
    is_text_ext(ext) || is_doc_ext(ext)
}

/// 默认是否索引该扩展名（文档 + 小体积配置 + 办公，不含代码/大体积数据）。
pub fn is_default_ext(ext: &str) -> bool {
    DEFAULT_TEXT_EXTS.contains(&ext) || DOC_EXTS.contains(&ext)
}

/// 索引优先级（越小越先）：首批同步只处理前 2000 个，办公文档与手写文档必须排在最前。
/// P0: 办公文档 + 手写标记文档
/// P1: 普通文本 / 配置 / 数据
/// P2: 日志等程序产物
pub fn ext_priority(ext: &str) -> u8 {
    const P0: &[&str] = &[
        "docx", "docm", "xlsx", "xlsm", "pptx", "pptm", "pps", "ppsx", "pot", "potx", "pdf",
        "md", "markdown", "rst", "adoc", "org", "tex", "bib",
    ];
    const P2: &[&str] = &["log", "tmp", "cache"];
    if P0.contains(&ext) {
        0
    } else if P2.contains(&ext) {
        2
    } else {
        1
    }
}

/// 默认数据库路径：exe 同目录下的 index.db（与当前工作目录无关）。
/// 优先级：-d / --db > DOCRAKE_DB 环境变量 > 本默认值。
pub fn default_db_path() -> std::path::PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("docrake"));
    exe.parent()
        .unwrap_or_else(|| Path::new("."))
        .join(DEFAULT_DB_NAME)
}

/// 将路径规范化为以 `/` 分隔的绝对路径字符串（DB 键）。
pub fn normalize_path(p: &Path) -> String {
    let s = p.to_string_lossy();
    // Windows 去掉 \\?\ 前缀
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    s.replace('\\', "/")
}

/// 路径的扩展名（小写，不含点）。
pub fn ext_of(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}
