//! 性能基准（#[ignore]，需 --release --ignored 手动运行）。
//! 用 corpus/（9600 文件，含 460 docx）测索引吞吐、库体积、搜索延迟。
//! 跑法：cargo test --release --test bench -- --ignored --nocapture

use std::path::{Path, PathBuf};
use std::time::Instant;

/// 找到 corpus 目录（相对 workspace 根）。
fn corpus() -> PathBuf {
    let candidates = [
        PathBuf::from("corpus"),
        PathBuf::from("D:/ScriptsHub/效率办公脚本/本机文档搜索/corpus"),
    ];
    for c in candidates {
        if c.is_dir() {
            return c;
        }
    }
    panic!("找不到 corpus 目录");
}

#[test]
#[ignore = "性能基准：需 --release --ignored 手动运行"]
fn bench_full_pipeline() {
    let root = corpus();
    let db = std::env::temp_dir().join("docrake-bench.db");
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{}", db.display(), suffix));
    }

    // 通过 CLI 参数构造 index args
    let args = docrake::cli::IndexArgs {
        roots: vec![root.clone()],
        all_roots: false,
        full: true,
        sync: true,
        jobs: Some(8),
        batch: 200,
        exts: Vec::new(),
        excludes: Vec::new(),
        includes: Vec::new(),
        max_size: 50 * 1024 * 1024,
        hidden: false,
        dry_run: false,
        on_error: docrake::cli::OnError::Skip,
        no_sync_cap: true,
    };

    println!("\n== docrake 基准：{:?} ==\n", root);
    let t0 = Instant::now();
    let report = docrake::commands::index::run_inner(&args, &db).expect("index");
    let index_sec = t0.elapsed().as_secs_f64();
    println!(
        "[index] scanned={} indexed={} failed={} 耗时 {:.2}s ({:.0} 篇/秒) 库 {:.1} MB",
        report.scanned,
        report.indexed,
        report.failed,
        index_sec,
        report.indexed as f64 / index_sec.max(0.001),
        report.db_bytes as f64 / 1024.0 / 1024.0
    );

    // 搜索延迟：10 条查询 × 50 轮
    let conn = docrake::index::open_read(&db).expect("open_read");
    let queries = [
        "项目文档", "配置参数", "认证流程", "部署步骤", "数据模型",
        "接口设计", "性能优化", "错误处理", "日志分析", "测试环境",
    ];
    let mut lat: Vec<f64> = Vec::new();
    let sa = docrake::cli::SearchArgs {
        query: Some(String::new()),
        list: false,
        limit: 20,
        offset: 0,
        exts: Vec::new(),
        root: None,
        sort: docrake::cli::SortKey::Relevance,
        mode: docrake::cli::SearchMode::Auto,
        snippet_chars: 60,
    };
    for q in queries {
        for _ in 0..50 {
            let mut a = docrake::cli::SearchArgs {
                query: Some(q.to_string()),
                ..sa.clone()
            };
            let t = Instant::now();
            let _ = docrake::search::search(&conn, &mut a, 60);
            lat.push(t.elapsed().as_secs_f64() * 1000.0);
        }
    }
    lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let avg = lat.iter().sum::<f64>() / lat.len() as f64;
    let p50 = lat[lat.len() / 2];
    let p95 = lat[(lat.len() as f64 * 0.95) as usize - 1];
    println!("[search] avg {:.3} ms | P50 {:.3} ms | P95 {:.3} ms", avg, p50, p95);

    // 增量空跑（注意 full=false，否则又全量重建）
    let inc_args = docrake::cli::IndexArgs {
        full: false,
        ..args.clone()
    };
    let t2 = Instant::now();
    let inc = docrake::commands::index::run_inner(&inc_args, &db).expect("incremental");
    let rescan = t2.elapsed().as_secs_f64();
    println!(
        "[incremental] scan {:.2}s skipped={} indexed={}",
        rescan, inc.skipped, inc.indexed
    );

    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{}", db.display(), suffix));
    }
    let _ = Path::new("");
}
