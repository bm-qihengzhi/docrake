use crate::cli::ClearArgs;
use crate::config::normalize_path;
use crate::index;
use crate::output::{self, exit};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Serialize)]
struct ClearData {
    deleted: usize,
    all: bool,
    remaining: usize,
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

    let deleted;
    let remaining;
    if args.all {
        // 直接删库文件（含 -wal/-shm），可绕过旧 schema 版本检查，下次打开自动建 v2 库
        deleted = std::fs::metadata(db).map(|m| m.len()).unwrap_or(0) as usize;
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", db.display(), suffix));
        }
        remaining = 0;
    } else {
        let conn = match index::open_write(db) {
            Ok(c) => c,
            Err(e) => {
                if as_json {
                    output::emit_error("clear", "DB_NOT_FOUND", &e.to_string());
                } else {
                    output::log("ERROR", &e.to_string());
                }
                return exit::ERROR;
            }
        };
        let mut n = 0;
        for r in &args.roots {
            let prefix = normalize_path(r);
            n += conn
                .execute("DELETE FROM files WHERE file_path LIKE ?1", [&format!("{}%", prefix)])
                .unwrap_or(0);
            conn.execute("DELETE FROM roots WHERE root_path=?1", [&prefix])
                .unwrap_or(0);
            conn.execute("DELETE FROM pending WHERE file_path LIKE ?1", [&format!("{}%", prefix)])
                .unwrap_or(0);
        }
        deleted = n;
        remaining = conn
            .query_row("SELECT count(*) FROM files", [], |r| r.get(0))
            .unwrap_or(0);
    }

    let data = ClearData {
        deleted,
        all: args.all,
        remaining,
    };
    if as_json {
        output::emit_json("clear", &data);
    } else {
        println!("已删除 {} 条索引记录，剩余 {} 条", data.deleted, data.remaining);
    }
    exit::OK
}
