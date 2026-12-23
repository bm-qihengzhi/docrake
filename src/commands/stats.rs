use crate::index;
use crate::output::{self, exit};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Serialize)]
struct ExtStat {
    ext: String,
    docs: i64,
}

#[derive(Debug, Serialize)]
struct RootStat {
    root: String,
    docs: i64,
}

#[derive(Debug, Serialize)]
struct StatsData {
    schema_version: String,
    docs: i64,
    error_docs: i64,
    pending: i64,
    db_bytes: u64,
    last_index_utc: String,
    exclude_summary: String,
    by_ext: Vec<ExtStat>,
    by_root: Vec<RootStat>,
}

pub fn run(db: &Path, as_json: bool) -> i32 {
    let conn = match index::open_read(db) {
        Ok(c) => c,
        Err(e) => {
            if as_json {
                output::emit_error("stats", "DB_NOT_FOUND", &e.to_string());
            } else {
                output::log("ERROR", &e.to_string());
            }
            return exit::ERROR;
        }
    };

    let docs: i64 = conn
        .query_row("SELECT count(*) FROM files", [], |r| r.get(0))
        .unwrap_or(0);
    let error_docs: i64 = conn
        .query_row("SELECT count(*) FROM files WHERE error IS NOT NULL", [], |r| r.get(0))
        .unwrap_or(0);
    let pending: i64 = conn
        .query_row("SELECT count(*) FROM pending", [], |r| r.get(0))
        .unwrap_or(0);
    let schema_version: String = conn
        .query_row("SELECT value FROM meta WHERE key='schema_version'", [], |r| r.get(0))
        .unwrap_or_else(|_| "?".to_string());
    let last_index_utc: String = conn
        .query_row("SELECT value FROM meta WHERE key='last_index_utc'", [], |r| r.get(0))
        .unwrap_or_else(|_| "".to_string());
    let db_bytes = std::fs::metadata(db).map(|m| m.len()).unwrap_or(0);

    let mut by_ext = Vec::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT file_ext, count(*) FROM files GROUP BY file_ext ORDER BY count(*) DESC",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok(ExtStat {
                ext: r.get(0)?,
                docs: r.get(1)?,
            })
        }) {
            for row in rows.flatten() {
                by_ext.push(row);
            }
        }
    }

    let mut by_root = Vec::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT root_path, count(*) AS n FROM roots \
         LEFT JOIN files ON file_path LIKE roots.root_path || '%' \
         GROUP BY root_path ORDER BY n DESC",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok(RootStat {
                root: r.get(0)?,
                docs: r.get(1)?,
            })
        }) {
            for row in rows.flatten() {
                by_root.push(row);
            }
        }
    }

    let file_rules = crate::config::load_exclude_file();
    let data = StatsData {
        schema_version,
        docs,
        error_docs,
        pending,
        db_bytes,
        last_index_utc,
        exclude_summary: crate::config::exclude_summary(&[], &[], &file_rules),
        by_ext,
        by_root,
    };

    if as_json {
        output::emit_json("stats", &data);
    } else {
        println!("文档总数: {}", data.docs);
        println!("错误文档: {}", data.error_docs);
        println!("待办队列: {}", data.pending);
        println!("数据库:   {} bytes", data.db_bytes);
        println!("schema:   {}", data.schema_version);
        println!("排除规则: {}", data.exclude_summary);
        println!("最后索引: {}", if data.last_index_utc.is_empty() { "从未" } else { &data.last_index_utc });
        if !data.by_ext.is_empty() {
            println!("\n按扩展名:");
            for e in &data.by_ext {
                println!("  {:<10} {}", e.ext, e.docs);
            }
        }
    }
    exit::OK
}
