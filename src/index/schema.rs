/// 建表 SQL（沿用 bench_index.py 已验证结构，meta/roots/indexed_at 为加法扩展）。
pub const INIT_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS files (
  id INTEGER PRIMARY KEY,
  file_path TEXT NOT NULL UNIQUE,
  file_name TEXT NOT NULL,
  file_ext TEXT NOT NULL,
  file_size INTEGER NOT NULL,
  file_mtime REAL NOT NULL,
  content_text TEXT,
  error TEXT,
  indexed_at REAL
);
CREATE INDEX IF NOT EXISTS idx_files_mtime ON files(file_mtime);
CREATE INDEX IF NOT EXISTS idx_files_ext   ON files(file_ext);

CREATE VIRTUAL TABLE IF NOT EXISTS files_search USING fts5(
  file_path, file_name, content_text,
  content='files',
  content_rowid='id',
  tokenize='trigram',
  detail=none
);
CREATE TRIGGER IF NOT EXISTS files_ai AFTER INSERT ON files BEGIN
  INSERT INTO files_search(rowid,file_path,file_name,content_text)
  VALUES (new.id,new.file_path,new.file_name,new.content_text);
END;
CREATE TRIGGER IF NOT EXISTS files_ad AFTER DELETE ON files BEGIN
  DELETE FROM files_search WHERE rowid=old.id;
END;
CREATE TRIGGER IF NOT EXISTS files_au AFTER UPDATE ON files BEGIN
  DELETE FROM files_search WHERE rowid=old.id;
  INSERT INTO files_search(rowid,file_path,file_name,content_text)
  VALUES (new.id,new.file_path,new.file_name,new.content_text);
END;

CREATE TABLE IF NOT EXISTS roots (
  root_path TEXT PRIMARY KEY,
  added_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

-- 待办队列：渐进式索引的计划清单，helper 只消费此表、不重新扫描目录
CREATE TABLE IF NOT EXISTS pending (
  id         INTEGER PRIMARY KEY,
  file_path  TEXT NOT NULL UNIQUE,
  file_name  TEXT NOT NULL,
  file_ext   TEXT NOT NULL,
  file_size  INTEGER NOT NULL,
  file_mtime REAL NOT NULL,
  op         TEXT NOT NULL DEFAULT 'upsert'
);
CREATE INDEX IF NOT EXISTS idx_pending_op ON pending(op);
"#;

pub const PRAGMAS: &str = r#"
PRAGMA journal_mode=WAL;
PRAGMA synchronous=NORMAL;
PRAGMA temp_store=MEMORY;
PRAGMA cache_size=-64000;
PRAGMA busy_timeout=30000;
"#;

pub const UPSERT_SQL: &str = r#"
INSERT OR REPLACE INTO files
 (file_path, file_name, file_ext, file_size, file_mtime, content_text, error, indexed_at)
VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
"#;
