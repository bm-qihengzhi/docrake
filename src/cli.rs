use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SortKey {
    Relevance,
    Mtime,
    Name,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SearchMode {
    Auto,
    Match,
    Like,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum OnError {
    Skip,
    Fail,
}

#[derive(Debug, Parser)]
#[command(
    name = "docrake",
    version,
    about = "本地文档全文搜索 CLI（FTS5 trigram，单二进制，脚本友好）"
)]
pub struct Cli {
    /// 数据库路径（可被 DOCRAKE_DB 环境变量覆盖）
    #[arg(short = 'd', long, global = true, env = "DOCRAKE_DB")]
    pub db: Option<PathBuf>,

    /// 输出 JSON 信封（stdout 只出数据）
    #[arg(long, global = true)]
    pub json: bool,

    /// stderr 日志级别：-v INFO，-vv DEBUG
    #[arg(short = 'v', action = clap::ArgAction::Count, global = true)]
    pub verbose: u8,

    /// 关闭进度输出
    #[arg(short = 'q', long, global = true)]
    pub quiet: bool,

    /// 不派生短命索引 helper（纯净同步模式）
    #[arg(long, global = true)]
    pub no_helper: bool,

    /// 内部用：派生 helper 的原始主进程 PID，用于链式续拉判活
    #[arg(long, global = true, hide = true)]
    pub origin_pid: Option<u32>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// 建立或更新索引
    Index(IndexArgs),
    /// 搜索文档
    Search(SearchArgs),
    /// 查看索引状态
    Stats,
    /// 清空并重建索引
    Rebuild(RebuildArgs),
    /// 只删除索引记录（不碰源文件）
    Clear(ClearArgs),
    /// 内部使用：短命 helper，消费待办队列
    #[command(hide = true)]
    IndexTick,
}

#[derive(Debug, Clone, clap::Args)]
pub struct IndexArgs {
    /// 待索引根目录（可多个）
    #[arg(required_unless_present = "all_roots")]
    pub roots: Vec<PathBuf>,

    /// 刷新 roots 表中所有已注册根（定时任务入口）
    #[arg(long)]
    pub all_roots: bool,

    /// 强制全量重建（忽略 mtime/size）
    #[arg(long)]
    pub full: bool,

    /// 同步跑完全部待办再返回（不限制首批、不派生 helper）
    #[arg(long)]
    pub sync: bool,

    /// 提取线程数
    #[arg(long)]
    pub jobs: Option<usize>,

    /// 每批 commit 的记录数
    #[arg(long, default_value_t = 200)]
    pub batch: usize,

    /// 只索引这些扩展名（可逗号分隔，可重复）
    #[arg(long = "ext", value_delimiter = ',')]
    pub exts: Vec<String>,

    /// 追加排除目录名（可逗号分隔，可重复）
    #[arg(long = "exclude", value_delimiter = ',')]
    pub excludes: Vec<String>,

    /// 强制包含模式（glob，可覆盖内置排除）
    #[arg(long = "include")]
    pub includes: Vec<String>,

    /// 跳过超过该字节数的文件
    #[arg(long, default_value_t = 50 * 1024 * 1024)]
    pub max_size: u64,

    /// 纳入隐藏文件/目录
    #[arg(long)]
    pub hidden: bool,

    /// 只输出待处理计划，不写库
    #[arg(long)]
    pub dry_run: bool,

    /// 单文件失败策略
    #[arg(long, value_enum, default_value_t = OnError::Skip)]
    pub on_error: OnError,

    /// 内部用：不限制首批同步处理量（rebuild / bench 使用）
    #[arg(skip)]
    pub no_sync_cap: bool,
}

#[derive(Debug, Clone, clap::Args)]
pub struct SearchArgs {
    /// 查询串（--list 时可省略）
    #[arg(required_unless_present = "list")]
    pub query: Option<String>,

    /// 浏览全库（按 mtime 倒序）
    #[arg(long)]
    pub list: bool,

    #[arg(long, default_value_t = 20)]
    pub limit: usize,

    #[arg(long, default_value_t = 0)]
    pub offset: usize,

    #[arg(long = "ext", value_delimiter = ',')]
    pub exts: Vec<String>,

    /// 路径前缀过滤
    #[arg(long)]
    pub root: Option<String>,

    #[arg(long, value_enum, default_value_t = SortKey::Relevance)]
    pub sort: SortKey,

    #[arg(long, value_enum, default_value_t = SearchMode::Auto)]
    pub mode: SearchMode,

    /// 片段半径（字符数，两侧）
    #[arg(long, default_value_t = 60)]
    pub snippet_chars: usize,
}

#[derive(Debug, clap::Args)]
pub struct RebuildArgs {
    /// 要重建的根（省略则用 roots 表全部）
    #[arg(required = false)]
    pub roots: Vec<PathBuf>,

    /// 重建后 VACUUM
    #[arg(long)]
    pub vacuum: bool,
}

#[derive(Debug, clap::Args)]
pub struct ClearArgs {
    /// 要清除的根
    #[arg(required_unless_present = "all")]
    pub roots: Vec<PathBuf>,

    /// 清空全库
    #[arg(long)]
    pub all: bool,

    /// 显式确认（无交互提示）
    #[arg(long)]
    pub yes: bool,

    /// 清除后执行 VACUUM 回收数据库空间（--all 时无意义）
    #[arg(long)]
    pub vacuum: bool,
}
