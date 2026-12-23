use serde::Serialize;

/// 一条搜索命中结果。
#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub size: u64,
    pub mtime: f64,
    pub score: f64,
    pub matches: usize,
    pub snippets: Vec<Snippet>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snippet {
    /// 带 [[...]] 高亮标记的文本，可移植。
    pub text: String,
    /// UTF-8 字节偏移半开区间 [start, end)。
    pub ranges: Vec<[usize; 2]>,
}

/// 索引过程中的一条记录（提取后、写库前）。
#[derive(Debug, Clone)]
pub struct ExtractedRecord {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub size: u64,
    pub mtime: f64,
    pub content: Option<String>,
    pub error: Option<String>,
    /// 提取时发现源文件已不存在（扫描与读取之间的时间差内被删除），应从索引移除而非记 error。
    pub missing: bool,
}

/// 扫到的文件轻量元数据。
#[derive(Debug, Clone)]
pub struct ScannedFile {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub size: u64,
    pub mtime: f64,
}

/// 索引报告的载荷。
#[derive(Debug, Clone, Serialize, Default)]
pub struct IndexReport {
    pub scanned: usize,
    pub indexed: usize,
    pub updated: usize,
    pub inserted: usize,
    pub deleted: usize,
    pub failed: usize,
    pub skipped: usize,
    pub cancelled: bool,
    pub elapsed_ms: f64,
    pub extract_ms: f64,
    pub write_ms: f64,
    pub db_bytes: u64,
    pub roots: Vec<String>,
    /// 尚未处理的待办数（渐进索引时 > 0）
    pub pending: usize,
    /// 是否派生了短命 helper
    pub helper_spawned: bool,
}
