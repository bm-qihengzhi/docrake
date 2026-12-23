//! 短命索引 helper：不继承标准流、不常驻、防堆积。
//!
//! - 主进程 search/index 结束后派生本进程，立即退出（脚本零等待）
//! - helper 消费 pending 队列最多 HELPER_BUDGET_SECS 秒后自动退出
//! - meta.helper_until 记录上一轮预计结束时间，未过期则不再派生，避免堆积

use crate::config::{DEFAULT_BATCH, HELPER_BUDGET_SECS};
use crate::commands::index::process_pending;
use crate::index;
use crate::output::ProgressReporter;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// 检查当前是否已有 helper 在预期运行期内，若无则派生一个。
/// 返回是否成功派生。
pub fn spawn_helper(db: &Path) -> bool {
    let Ok(conn) = index::open_write(db) else {
        return false;
    };
    let until: u64 = index::get_meta(&conn, "helper_until")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    if epoch_secs() < until {
        return false;
    }

    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let mut cmd = Command::new(exe);
    cmd.arg("-d")
        .arg(db)
        .arg("--no-helper")
        .arg("-q")
        .arg("index-tick")
        // 关键：不继承父进程任何标准流，否则脚本的 stdout 管道不会 EOF
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        cmd.creation_flags(0x00000008 | 0x00000200);
    }

    if cmd.spawn().is_err() {
        return false;
    }

    let new_until = epoch_secs() + HELPER_BUDGET_SECS;
    let _ = index::set_meta(&conn, "helper_until", &new_until.to_string());
    true
}

/// helper 进程入口：消费 pending 队列，最多运行 HELPER_BUDGET_SECS 秒。
pub fn run_tick(db: &Path) -> i32 {
    let Ok(conn) = index::open_write(db) else {
        return 2;
    };
    if index::pending_count(&conn) == 0 {
        return 0;
    }
    drop(conn);

    let jobs = std::thread::available_parallelism()
        .map(|n| n.get().min(2).max(1))
        .unwrap_or(1);
    let progress = ProgressReporter::new(false, true);
    match process_pending(
        db,
        jobs,
        DEFAULT_BATCH,
        usize::MAX,
        HELPER_BUDGET_SECS,
        &progress,
    ) {
        Ok(_) => 0,
        Err(_) => 2,
    }
}
