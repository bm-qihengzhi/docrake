pub mod schema;

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OpenFlags};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::SCHEMA_VERSION;
use crate::model::ExtractedRecord;

pub fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// 打开写连接：若 DB 或父目录不存在则自动创建并初始化 schema。
pub fn open_write(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("无法创建数据库目录 {:?}", parent))?;
        }
    }
    let is_new = !path.exists();
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
    )
    .with_context(|| format!("无法打开数据库 {:?}", path))?;
    conn.execute_batch(PRAGMAS)?;
    // INIT_SQL 全部 IF NOT EXISTS，旧库也执行以平滑升级新表/新 meta 键
    let _ = is_new;
    init_schema(&conn)?;
    check_schema_version(&conn)?;
    Ok(conn)
}

/// 旧库（schema v1，detail=full）与新代码不兼容，需重建索引。
fn check_schema_version(conn: &Connection) -> Result<()> {
    let ver = get_meta(conn, "schema_version").unwrap_or_default();
    if ver != SCHEMA_VERSION {
        anyhow::bail!(
            "索引库 schema v{} 与当前程序 v{} 不兼容，请运行 \
             `docrake clear --all --yes` 后重新索引（不会触碰源文件）",
            ver,
            SCHEMA_VERSION
        );
    }
    Ok(())
}

/// 打开只读连接（search/stats）：DB 不存在时返回 Err。
pub fn open_read(path: &Path) -> Result<Connection> {
    if !path.exists() {
        anyhow::bail!("数据库不存在: {}", path.display());
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("无法打开数据库 {:?}", path))?;
    conn.execute_batch("PRAGMA query_only=ON; PRAGMA busy_timeout=30000;")?;
    check_schema_version(&conn)?;
    Ok(conn)
}

/// 初始化 schema（含 meta 初始值）。
pub fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(schema::INIT_SQL)?;
    conn.execute(
        "INSERT OR IGNORE INTO meta(key,value) VALUES ('schema_version', ?1)",
        params![SCHEMA_VERSION],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO meta(key,value) VALUES ('last_index_utc','')",
        [],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO meta(key,value) VALUES ('helper_until','0')",
        [],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO meta(key,value) VALUES ('last_incremental_scan_utc','0')",
        [],
    )?;
    Ok(())
}

use schema::PRAGMAS;

/// 写一条记录（调用方需自行管理事务）。
pub fn upsert(conn: &Connection, rec: &ExtractedRecord, ts: f64) -> Result<()> {
    conn.execute(
        schema::UPSERT_SQL,
        params![
            rec.path,
            rec.name,
            rec.ext,
            rec.size as i64,
            rec.mtime,
            rec.content,
            rec.error,
            ts,
        ],
    )?;
    Ok(())
}

/// 删除一条记录。
pub fn delete_by_path(conn: &Connection, path: &str) -> Result<()> {
    conn.execute("DELETE FROM files WHERE file_path=?1", params![path])?;
    Ok(())
}

/// 读取所有已索引元数据（增量比对用）。
pub fn load_meta(conn: &Connection) -> Result<std::collections::HashMap<String, (f64, u64, bool)>> {
    let mut stmt = conn.prepare(
        "SELECT file_path, file_mtime, file_size, error FROM files",
    )?;
    let rows = stmt.query_map([], |r| {
        let path: String = r.get(0)?;
        let mtime: f64 = r.get(1)?;
        let size: i64 = r.get(2)?;
        let error: Option<String> = r.get(3)?;
        Ok((path, (mtime, size as u64, error.is_some())))
    })?;
    let mut map = std::collections::HashMap::new();
    for row in rows {
        let (k, v) = row?;
        map.insert(k, v);
    }
    Ok(map)
}

/// 注册索引根。
pub fn register_root(conn: &Connection, root: &str, ts: f64) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO roots(root_path, added_at) VALUES (?1, ?2)",
        params![root, ts],
    )?;
    Ok(())
}

/// 读取所有已注册根。
pub fn list_roots(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT root_path FROM roots ORDER BY root_path")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// 更新 meta 键值。
pub fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO meta(key,value) VALUES (?1,?2)",
        params![key, value],
    )?;
    Ok(())
}

/// 读取 meta 键值。
pub fn get_meta(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM meta WHERE key=?1", params![key], |r| r.get(0))
        .ok()
}

/// 待办任务（从 pending 表取出）
#[derive(Debug, Clone)]
pub struct PendingTask {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub size: u64,
    pub mtime: f64,
    pub op: String,
}

pub fn pending_count(conn: &Connection) -> usize {
    conn.query_row("SELECT count(*) FROM pending", [], |r| r.get(0))
        .unwrap_or(0)
}

/// 清空待办队列。
pub fn clear_pending(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM pending", [])?;
    Ok(())
}

/// 批量写入待办任务。
pub fn queue_pending(conn: &Connection, tasks: &[PendingTask]) -> Result<()> {
    let mut stmt = conn.prepare(
        "INSERT OR REPLACE INTO pending (file_path,file_name,file_ext,file_size,file_mtime,op) \
         VALUES (?1,?2,?3,?4,?5,?6)",
    )?;
    for t in tasks {
        stmt.execute(params![
            t.path, t.name, t.ext, t.size as i64, t.mtime, t.op
        ])?;
    }
    Ok(())
}

/// 取出最多 limit 条待办任务（按 id 顺序）。
pub fn take_pending(conn: &Connection, limit: usize) -> Result<Vec<PendingTask>> {
    let mut stmt = conn.prepare(
        "SELECT file_path,file_name,file_ext,file_size,file_mtime,op \
         FROM pending ORDER BY id LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![limit as i64], |r| {
        Ok(PendingTask {
            path: r.get(0)?,
            name: r.get(1)?,
            ext: r.get(2)?,
            size: r.get::<_, i64>(3)? as u64,
            mtime: r.get(4)?,
            op: r.get(5)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// 删除已处理的待办任务。
pub fn remove_pending(conn: &Connection, path: &str) -> Result<()> {
    conn.execute("DELETE FROM pending WHERE file_path=?1", params![path])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_write_creates_missing_parent_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("a/b/c/docrake.db");
        assert!(!db.parent().unwrap().exists());
        let conn = open_write(&db).unwrap();
        assert!(db.exists());
        assert_eq!(get_meta(&conn, "schema_version").as_deref(), Some(SCHEMA_VERSION));
        drop(conn);
        // open_read 不应创建目录
        let missing = dir.path().join("not/created/docrake.db");
        assert!(open_read(&missing).is_err());
        assert!(!missing.parent().unwrap().exists());
    }
}
