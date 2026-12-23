use crate::cli::{IndexArgs, OnError, RebuildArgs};
use crate::config::{normalize_path, DEFAULT_BATCH};
use crate::index;
use crate::output::{self, exit};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Serialize)]
struct RebuildData {
    cleared: usize,
    reindexed: bool,
    roots: Vec<String>,
    elapsed_ms: f64,
}

pub fn run(args: &RebuildArgs, db: &Path, as_json: bool) -> i32 {
    let start = std::time::Instant::now();
    let conn = match index::open_write(db) {
        Ok(c) => c,
        Err(e) => {
            if as_json {
                output::emit_error("rebuild", "DB_NOT_FOUND", &e.to_string());
            } else {
                output::log("ERROR", &e.to_string());
            }
            return exit::ERROR;
        }
    };

    let roots: Vec<_> = if args.roots.is_empty() {
        index::list_roots(&conn).unwrap_or_default()
    } else {
        args.roots.iter().map(|r| normalize_path(r)).collect()
    };

    let mut cleared = 0usize;
    for r in &roots {
        cleared += conn
            .execute("DELETE FROM files WHERE file_path LIKE ?1", [&format!("{}%", r)])
            .unwrap_or(0);
    }
    drop(conn);

    let idx_args = IndexArgs {
        roots: roots.iter().map(|r| std::path::PathBuf::from(r)).collect(),
        all_roots: false,
        full: true,
        sync: true,
        jobs: None,
        batch: DEFAULT_BATCH,
        exts: Vec::new(),
        excludes: Vec::new(),
        includes: Vec::new(),
        max_size: 50 * 1024 * 1024,
        hidden: false,
        dry_run: false,
        on_error: OnError::Skip,
        no_sync_cap: true,
    };
    let reindexed = super::index::run_inner(&idx_args, db).is_ok();

    if args.vacuum {
        if let Ok(c) = index::open_write(db) {
            let _ = c.execute_batch("VACUUM;");
        }
    }

    let data = RebuildData {
        cleared,
        reindexed,
        roots,
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
    };
    if as_json {
        output::emit_json("rebuild", &data);
    } else {
        println!(
            "重建完成：清除 {} 条，根 {:?}，耗时 {:.2}s",
            data.cleared,
            data.roots,
            data.elapsed_ms / 1000.0
        );
    }
    if reindexed {
        exit::OK
    } else {
        exit::ERROR
    }
}
