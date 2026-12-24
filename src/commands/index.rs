use crate::cli::IndexArgs;
use crate::config::{normalize_path, FIRST_BATCH_DOCS, FIRST_BATCH_SECS};
use crate::extract;
use crate::helper;
use crate::index::{self, now_secs, PendingTask};
use crate::model::{ExtractedRecord, IndexReport};
use crate::output::{self, exit, ProgressReporter};
use crate::scan::{self, ScanOptions};
use anyhow::Result;
use rayon::ThreadPoolBuilder;
use rusqlite::Connection;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Instant;

pub fn run(args: &IndexArgs, db: &Path, as_json: bool, quiet: bool, no_helper: bool) -> i32 {
    let progress = ProgressReporter::new(as_json, quiet);
    match run_inner_with_progress(args, db, &progress, no_helper) {
        Ok(report) => {
            progress.finish();
            if as_json {
                output::emit_json("index", &report);
            } else {
                println!(
                    "扫描 {} | 新增 {} 更新 {} 跳过 {} 删除 {} 失败 {} | 待办 {} | 耗时 {:.2}s",
                    report.scanned, report.inserted, report.updated, report.skipped,
                    report.deleted, report.failed, report.pending, report.elapsed_ms / 1000.0
                );
            }
            exit::OK
        }
        Err(e) => {
            progress.finish();
            if as_json {
                output::emit_error("index", "INDEX_FAILED", &e.to_string());
            } else {
                output::log("ERROR", &e.to_string());
            }
            exit::ERROR
        }
    }
}

/// 供 rebuild / bench 等内部调用（同步全量、不派生 helper）。
pub fn run_inner(args: &IndexArgs, db: &Path) -> Result<IndexReport> {
    let args = IndexArgs {
        no_sync_cap: true,
        ..args.clone()
    };
    run_inner_with_progress(&args, db, &ProgressReporter::new(false, true), true)
}

fn collect_plan(
    args: &IndexArgs,
    db: &Path,
    progress: &ProgressReporter,
    retry_errors: bool,
) -> Result<(Vec<PendingTask>, IndexReport)> {
    let t0 = Instant::now();
    let conn = index::open_write(db)?;
    let meta = index::load_meta(&conn)?;

    let roots: Vec<PathBuf> = if args.all_roots {
        index::list_roots(&conn)?
            .into_iter()
            .map(PathBuf::from)
            .collect()
    } else {
        args.roots.clone()
    };
    if roots.is_empty() {
        anyhow::bail!("没有可索引的根目录");
    }

    let file_rules = crate::config::load_exclude_file();
    let (includes, exclude_globs) = split_rules(&file_rules, &args.includes);

    let scan_opts = ScanOptions {
        exts: args.exts.clone(),
        excludes: args.excludes.clone(),
        includes,
        exclude_globs,
        max_size: args.max_size,
        hidden: args.hidden,
        db_exclude: scan::db_exclude_set(db),
    };
    let scanned = scan::scan(&roots, &scan_opts)?;
    progress.milestone("scan", scanned.len(), scanned.len(), t0.elapsed().as_secs_f64() * 1000.0);

    let mut report = IndexReport {
        scanned: scanned.len(),
        roots: roots.iter().map(|r| normalize_path(r)).collect(),
        ..Default::default()
    };

    let root_prefixes: Vec<String> = roots.iter().map(|r| normalize_path(r)).collect();
    let mut tasks: Vec<PendingTask> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    for f in &scanned {
        seen_paths.insert(f.path.clone());
        let need = match meta.get(&f.path) {
            None => true,
            Some((m, s, has_err)) => {
                if *has_err && retry_errors {
                    true
                } else if args.full {
                    true
                } else {
                    (m - f.mtime).abs() > 1e-6 || *s != f.size
                }
            }
        };
        if need {
            if !meta.contains_key(&f.path) {
                report.inserted += 1;
            } else {
                report.updated += 1;
            }
            tasks.push(PendingTask {
                path: f.path.clone(),
                name: f.name.clone(),
                ext: f.ext.clone(),
                size: f.size,
                mtime: f.mtime,
                op: "upsert".to_string(),
            });
        } else {
            report.skipped += 1;
        }
    }

    let mut to_delete: Vec<String> = Vec::new();
    for path in meta.keys() {
        if !seen_paths.contains(path)
            && root_prefixes.iter().any(|r| path.starts_with(r))
        {
            to_delete.push(path.clone());
        }
    }
    report.deleted = to_delete.len();
    for path in &to_delete {
        tasks.push(PendingTask {
            path: path.clone(),
            name: Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            ext: String::new(),
            size: 0,
            mtime: 0.0,
            op: "delete".to_string(),
        });
    }

    // 按扩展名优先级稳定排序：首批同步（2000 个）优先覆盖真正的文档，
    // txt/log 等海量文本交给后续 helper 渐进消化。
    tasks.sort_by_key(|t| crate::config::ext_priority(&t.ext));

    progress.milestone("todo", tasks.len(), scanned.len(), t0.elapsed().as_secs_f64() * 1000.0);
    Ok((tasks, report))
}

/// 拆分排除文件与 CLI 的 include / exclude glob 规则。
fn split_rules(file_rules: &[String], cli_includes: &[String]) -> (Vec<String>, Vec<String>) {
    let mut includes = cli_includes.to_vec();
    let mut excludes = Vec::new();
    for r in file_rules {
        if let Some(p) = r.strip_prefix('!') {
            includes.push(p.trim().to_string());
        } else {
            excludes.push(r.clone());
        }
    }
    (includes, excludes)
}

pub fn run_inner_with_progress(
    args: &IndexArgs,
    db: &Path,
    progress: &ProgressReporter,
    no_helper: bool,
) -> Result<IndexReport> {
    // 短等活跃 helper 退出，避免与后台自动刷新同时重写 pending 队列
    let _ = crate::helper::wait_until_idle(db, std::time::Duration::from_secs(2));

    let t0 = Instant::now();
    let (tasks, mut report) = collect_plan(args, db, progress, true)?;

    // 写入待办队列（覆盖旧队列），单事务保证原子性；失败回滚，旧队列不受影响
    {
        let conn = index::open_write(db)?;
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let result = (|| -> Result<()> {
            index::clear_pending(&conn)?;
            index::queue_pending(&conn, &tasks)?;
            Ok(())
        })();
        match result {
            Ok(()) => conn.execute_batch("COMMIT;")?,
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(e);
            }
        }
    }

    if args.dry_run {
        report.pending = tasks.len();
        report.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        return Ok(report);
    }

    // 实测 1→16 线程总耗时几乎不变（写库是单线程瓶颈），默认 4 足够，避免无谓占核
    let jobs = args.jobs.unwrap_or(4);
    let sync_all = args.sync || args.no_sync_cap;
    let (max_docs, max_secs) = if sync_all {
        (usize::MAX, u64::MAX)
    } else {
        (FIRST_BATCH_DOCS, FIRST_BATCH_SECS)
    };

    let t_proc = Instant::now();
    let (processed, failed) =
        process_pending(db, jobs, args.batch, max_docs, max_secs, progress, false)?;
    report.failed = failed;
    report.indexed = processed;
    report.extract_ms = t_proc.elapsed().as_secs_f64() * 1000.0;
    report.write_ms = report.extract_ms;

    // 同步首批完成后，若还有剩余且允许，派生短命 helper（--sync 不派生）
    {
        let conn = index::open_write(db)?;
        report.pending = index::pending_count(&conn);
        if !sync_all && !no_helper && report.pending > 0 {
            report.helper_spawned = helper::spawn_helper(db);
        } else {
            report.helper_spawned = false;
        }
    }

    report.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    report.db_bytes = std::fs::metadata(db).map(|m| m.len()).unwrap_or(0);

    // 注册根 + 更新时间
    {
        let conn = index::open_write(db)?;
        let ts = now_secs();
        for r in &report.roots {
            index::register_root(&conn, r, ts)?;
        }
        index::set_meta(
            &conn,
            "last_index_utc",
            &chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        )?;
    }
    Ok(report)
}

/// search 触发的自动增量刷新：按已注册根做三态比对，生成待办队列。
/// 不重试 error 记录（避免后台反复啃永久损坏文件），roots 为空时直接返回 0。
pub fn incremental_refresh(db: &Path) -> Result<usize> {
    {
        let conn = index::open_write(db)?;
        if index::list_roots(&conn)?.is_empty() {
            return Ok(0);
        }
    }
    let args = IndexArgs {
        roots: Vec::new(),
        all_roots: true,
        full: false,
        sync: false,
        jobs: None,
        batch: crate::config::DEFAULT_BATCH,
        exts: Vec::new(),
        excludes: Vec::new(),
        includes: Vec::new(),
        max_size: crate::config::DEFAULT_MAX_SIZE,
        hidden: false,
        dry_run: false,
        on_error: crate::cli::OnError::Skip,
        no_sync_cap: false,
    };
    let progress = ProgressReporter::new(false, true);
    let (tasks, _report) = collect_plan(&args, db, &progress, false)?;
    if tasks.is_empty() {
        return Ok(0);
    }
    let conn = index::open_write(db)?;
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let result = (|| -> Result<()> {
        index::clear_pending(&conn)?;
        index::queue_pending(&conn, &tasks)?;
        Ok(())
    })();
    match result {
        Ok(()) => conn.execute_batch("COMMIT;")?,
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(e);
        }
    }
    Ok(tasks.len())
}

/// 消费待办队列的核心管线（首批同步与短命 helper 共用）。
/// 返回 (已处理条数, 失败条数)。
pub fn process_pending(
    db: &Path,
    jobs: usize,
    batch: usize,
    max_docs: usize,
    max_secs: u64,
    progress: &ProgressReporter,
    polite: bool,
) -> Result<(usize, usize)> {
    let batch = batch.max(1);
    let start = Instant::now();
    let deadline = if max_secs == u64::MAX {
        None
    } else {
        Some(start + std::time::Duration::from_secs(max_secs))
    };
    let mut total_processed = 0usize;
    let mut total_failed = 0usize;
    // 进度分母固定为本次开始时的待办总数，避免显示为「本批 2000/2000」
    let total_work = {
        let conn = index::open_write(db)?;
        index::pending_count(&conn)
    };

    loop {
        if total_processed >= max_docs || start.elapsed().as_secs() >= max_secs {
            break;
        }
        let conn = index::open_write(db)?;
        let remaining = max_docs - total_processed;
        let tasks = index::take_pending(&conn, remaining.min(2000))?;
        if tasks.is_empty() {
            break;
        }
        drop(conn);

        let (upserts, deletes): (Vec<PendingTask>, Vec<PendingTask>) =
            tasks.into_iter().partition(|t| t.op != "delete");

        // 删除操作直接在一个事务里完成
        if !deletes.is_empty() {
            let conn = index::open_write(db)?;
            conn.execute_batch("BEGIN IMMEDIATE;")?;
            for t in &deletes {
                index::delete_by_path(&conn, &t.path)?;
                index::remove_pending(&conn, &t.path)?;
            }
            conn.execute_batch("COMMIT;")?;
        }

        // upsert 并行提取 + 有界 channel + 单 writer 批量 commit
        if !upserts.is_empty() {
            let (n, f) = run_upsert_batch(
                db, upserts, jobs, batch, progress, total_processed, total_work, deadline, polite,
            )?;
            total_processed += n;
            total_failed += f;
        }
        total_processed += deletes.len();

        progress.tick(
            total_processed,
            total_work,
            total_failed,
            start.elapsed().as_secs_f64() * 1000.0,
        );
    }
    Ok((total_processed, total_failed))
}

fn run_upsert_batch(
    db: &Path,
    tasks: Vec<PendingTask>,
    jobs: usize,
    batch: usize,
    progress: &ProgressReporter,
    base_done: usize,
    total_work: usize,
    deadline: Option<Instant>,
    polite: bool,
) -> Result<(usize, usize)> {
    let (tx, rx) = mpsc::sync_channel::<ExtractedRecord>(jobs * 2);
    let pool = ThreadPoolBuilder::new().num_threads(jobs).build()?;
    let batch_size = tasks.len();

    let extract_handle = std::thread::spawn(move || {
        pool.install(|| {
            use rayon::prelude::*;
            tasks.par_iter().for_each(|t| {
                // 硬性时间上限：首批最多 10 秒，超时即跳过剩余任务
                if deadline.map_or(false, |d| Instant::now() >= d) {
                    return;
                }
                let name = t.name.clone();
                let ext = t.ext.clone();
                let mut out = ExtractedRecord {
                    path: t.path.clone(),
                    name,
                    ext: ext.clone(),
                    size: t.size,
                    mtime: t.mtime,
                    content: None,
                    error: None,
                    missing: false,
                };
                let p = PathBuf::from(&t.path);
                match extract::extract(&p, &ext) {
                    Ok(r) => out.content = Some(r.text),
                    Err(e) => {
                        // 扫描入队后、实际读取前文件被删除：标记 missing，由 writer 删除记录
                        if !p.exists() {
                            out.missing = true;
                        } else {
                            out.error = Some(format!("ERR|{}", e));
                        }
                    }
                }
                let _ = tx.send(out);
            });
        });
    });

    let writer_progress = progress.clone();
    let writer_start = Instant::now();
    let db_owned = db.to_path_buf();
    let writer_handle = std::thread::spawn(move || -> Result<(usize, usize)> {
        let conn = Connection::open(db_owned)?;
        conn.execute_batch("PRAGMA busy_timeout=30000;")?;
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let mut n = 0usize;
        let mut failed = 0usize;
        let mut buffer: Vec<ExtractedRecord> = Vec::with_capacity(batch);

        let flush = |conn: &Connection, buffer: &mut Vec<ExtractedRecord>| -> Result<()> {
            if buffer.is_empty() {
                return Ok(());
            }
            let ts = now_secs();
            for rec in buffer.iter() {
                if rec.missing {
                    index::delete_by_path(conn, &rec.path)?;
                } else {
                    index::upsert(conn, rec, ts)?;
                }
                index::remove_pending(conn, &rec.path)?;
            }
            buffer.clear();
            Ok(())
        };

        for rec in rx {
            // 硬性时间上限：超时即停止消费，未处理的任务仍留在 pending 表
            if deadline.map_or(false, |d| Instant::now() >= d) {
                break;
            }
            if rec.error.is_some() {
                failed += 1;
            }
            buffer.push(rec);
            n += 1;
            if buffer.len() >= batch {
                flush(&conn, &mut buffer)?;
                conn.execute_batch("COMMIT; BEGIN IMMEDIATE;")?;
                // helper 每批提交后短暂让路，把磁盘 IO 让给前台搜索
                if polite {
                    std::thread::sleep(std::time::Duration::from_millis(30));
                }
            }
            writer_progress.tick(
                base_done + n,
                total_work,
                failed,
                writer_start.elapsed().as_secs_f64() * 1000.0,
            );
        }
        flush(&conn, &mut buffer)?;
        conn.execute_batch("COMMIT;")?;
        Ok((n, failed))
    });

    extract_handle.join().map_err(|_| anyhow::anyhow!("提取线程 panic"))?;
    let result = writer_handle.join().map_err(|_| anyhow::anyhow!("写库线程 panic"))??;
    let _ = batch_size;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_refresh_detects_changes() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("test.db");
        let conn = index::open_write(&db).unwrap();
        assert_eq!(incremental_refresh(&db).unwrap(), 0); // 无 roots 时不扫

        let root = normalize_path(dir.path());
        index::register_root(&conn, &root, 1.0).unwrap();
        let f = dir.path().join("a.txt");
        std::fs::write(&f, "hello docrake").unwrap();

        // 首次刷新：新增 1 条
        assert_eq!(incremental_refresh(&db).unwrap(), 1);
        let tasks = index::take_pending(&conn, 10).unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].op, "upsert");
        index::remove_pending(&conn, &tasks[0].path).unwrap();

        // 消费待办后写入 files 表
        let rec = ExtractedRecord {
            path: tasks[0].path.clone(),
            name: tasks[0].name.clone(),
            ext: tasks[0].ext.clone(),
            size: tasks[0].size,
            mtime: tasks[0].mtime,
            content: Some("hello docrake".to_string()),
            error: None,
            missing: false,
        };
        index::upsert(&conn, &rec, 2.0).unwrap();
        drop(conn);

        // 无变动时刷新不生成待办
        assert_eq!(incremental_refresh(&db).unwrap(), 0);

        // 修改文件后刷新：检测到 1 条更新
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&f, "hello docrake updated content").unwrap();
        assert_eq!(incremental_refresh(&db).unwrap(), 1);
        let conn = index::open_write(&db).unwrap();
        let tasks = index::take_pending(&conn, 10).unwrap();
        assert_eq!(tasks.len(), 1);
        index::remove_pending(&conn, &tasks[0].path).unwrap();
        drop(conn);

        // 删除文件后刷新：生成 1 条删除待办
        std::fs::remove_file(&f).unwrap();
        assert_eq!(incremental_refresh(&db).unwrap(), 1);
        let conn = index::open_write(&db).unwrap();
        let tasks = index::take_pending(&conn, 10).unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].op, "delete");
    }
}
