use crate::cli::ClearArgs;
use crate::config::normalize_path;
use crate::{helper, index};
use crate::output::{self, exit};
use anyhow::Context;
use serde::Serialize;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Serialize)]
struct ClearData {
    deleted: usize,
    all: bool,
    remaining: usize,
    vacuumed: bool,
}

pub fn run(args: &ClearArgs, db: &Path, as_json: bool) -> i32 {
    if !args.yes {
        let msg = "安全开关：清除索引必须显式传 --yes（此命令只删索引记录，不会触碰源文件）";
        if as_json {
            output::emit_error("clear", "CONFIRM_REQUIRED", msg);
        } else {
            output::log("ERROR", msg);
        }
        return exit::ERROR;
    }

    let fail = |code: &str, msg: String| -> i32 {
        if as_json {
            output::emit_error("clear", code, &msg);
        } else {
            output::log("ERROR", &msg);
        }
        exit::ERROR
    };

    // 等待活跃 helper 结束，避免与后台写进程争抢 DB 文件或残留锁
    if !helper::wait_until_idle(db, Duration::from_secs(35)) {
        return fail(
            "ACTIVE_HELPER",
            "索引 helper 仍在运行，无法安全清除；请稍后重试".to_string(),
        );
    }

    let deleted;
    let remaining;
    let vacuumed;
    if args.all {
        // 直接删库文件（含 -wal/-shm），可绕过旧 schema 版本检查，下次打开自动建 v2 库
        deleted = std::fs::metadata(db).map(|m| m.len()).unwrap_or(0) as usize;
        for suffix in ["", "-wal", "-shm"] {
            let p = format!("{}{}", db.display(), suffix);
            match std::fs::remove_file(&p) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return fail(
                        "CLEAR_FAILED",
                        format!("删除 {:?} 失败: {}", p, e),
                    );
                }
            }
        }
        helper::remove_lock_file(db);
        remaining = 0;
        vacuumed = false;
    } else {
        let conn = match index::open_write(db) {
            Ok(c) => c,
            Err(e) => return fail("DB_NOT_FOUND", e.to_string()),
        };
        let tx_result = (|| -> anyhow::Result<usize> {
            conn.execute_batch("BEGIN IMMEDIATE;")?;
            let mut n = 0;
            for r in &args.roots {
                let prefix = normalize_path(r);
                n += conn.execute(
                    "DELETE FROM files WHERE file_path LIKE ?1",
                    [&format!("{}%", prefix)],
                )?;
                conn.execute("DELETE FROM roots WHERE root_path=?1", [&prefix])?;
                conn.execute(
                    "DELETE FROM pending WHERE file_path LIKE ?1",
                    [&format!("{}%", prefix)],
                )?;
            }
            conn.execute_batch("COMMIT;")?;
            Ok(n)
        })();
        deleted = match tx_result {
            Ok(n) => n,
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return fail("CLEAR_FAILED", e.to_string());
            }
        };
        remaining = conn
            .query_row("SELECT count(*) FROM files", [], |r| r.get(0))
            .unwrap_or(0);
        vacuumed = if args.vacuum {
            conn.execute_batch("VACUUM;")
                .context("VACUUM 失败")
                .is_ok()
        } else {
            false
        };
    }

    let data = ClearData {
        deleted,
        all: args.all,
        remaining,
        vacuumed,
    };
    if as_json {
        output::emit_json("clear", &data);
    } else {
        println!("已删除 {} 条索引记录，剩余 {} 条", data.deleted, data.remaining);
    }
    exit::OK
}
