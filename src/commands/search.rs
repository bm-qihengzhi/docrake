use crate::cli::SearchArgs;
use crate::helper;
use crate::index;
use crate::output::{self, exit};
use crate::search;
use serde::Serialize;
use std::path::Path;
use std::time::Instant;

#[derive(Debug, Serialize)]
struct IndexProgress {
    done: usize,
    total: usize,
    pending: usize,
}

#[derive(Debug, Serialize)]
struct SearchData {
    query: String,
    strategy: String,
    total: usize,
    count: usize,
    elapsed_ms: f64,
    hits: Vec<crate::model::SearchHit>,
    partial: bool,
    warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    index_progress: Option<IndexProgress>,
}

pub fn run(args: &SearchArgs, db: &Path, as_json: bool, no_helper: bool) -> i32 {
    let t0 = Instant::now();
    let conn = match index::open_read(db) {
        Ok(c) => c,
        Err(e) => {
            let hint = "尚未建立索引，请先运行 docrake index <目录>";
            if as_json {
                output::emit_error("search", "DB_NOT_FOUND", &format!("{}；{}", e, hint));
            } else {
                output::log("ERROR", hint);
            }
            return exit::ERROR;
        }
    };

    let outcome = match search::search(&conn, args, args.snippet_chars) {
        Ok(o) => o,
        Err(e) => {
            if as_json {
                output::emit_error("search", "SEARCH_FAILED", &e.to_string());
            } else {
                output::log("ERROR", &e.to_string());
            }
            return exit::ERROR;
        }
    };

    let done: usize = conn
        .query_row("SELECT count(*) FROM files", [], |r| r.get(0))
        .unwrap_or(0);
    let pending: usize = conn
        .query_row("SELECT count(*) FROM pending", [], |r| r.get(0))
        .unwrap_or(0);
    drop(conn);

    let index_progress = if pending > 0 {
        Some(IndexProgress {
            done,
            total: done + pending,
            pending,
        })
    } else {
        None
    };

    // 结果计算完毕，派生短命 helper：有待办则消费，否则按节流间隔做自动增量刷新
    // （进程锁 + CreateProcessW 不继承句柄，脚本零等待）
    if !no_helper {
        let _ = helper::spawn_helper(db);
    }

    let data = SearchData {
        query: args.query.clone().unwrap_or_default(),
        strategy: outcome.strategy.clone(),
        total: outcome.total,
        count: outcome.hits.len(),
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        hits: outcome.hits,
        partial: outcome.partial,
        warnings: outcome.warnings,
        index_progress,
    };

    if as_json {
        output::emit_json("search", &data);
    } else {
        for h in &data.hits {
            println!(
                "{}  ({}, {}, {} 处命中, score {:.1})",
                h.path,
                human_size(h.size),
                format_epoch(h.mtime),
                h.matches,
                h.score
            );
            for s in &h.snippets {
                println!("  {}", s.text);
            }
        }
        if let Some(p) = &data.index_progress {
            eprintln!("索引进行中：{}/{}（待办 {}）", p.done, p.total, p.pending);
        }
        eprintln!(
            "命中 {} / {} 条，策略 {}，耗时 {:.2}ms",
            data.count, data.total, data.strategy, data.elapsed_ms
        );
    }

    if data.count == 0 {
        exit::NO_HITS
    } else {
        exit::OK
    }
}

fn human_size(n: u64) -> String {
    if n < 1024 {
        format!("{} B", n)
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / 1024.0 / 1024.0)
    }
}

fn format_epoch(ts: f64) -> String {
    use chrono::{TimeZone, Utc};
    let secs = ts as i64;
    match Utc.timestamp_opt(secs, 0).single() {
        Some(dt) => dt.format("%Y-%m-%d %H:%M").to_string(),
        None => "-".to_string(),
    }
}
