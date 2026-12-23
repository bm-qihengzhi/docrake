//! 搜索核心：trigram MATCH / LIKE 兜底 / snippet / 排序。

use crate::cli::{SearchArgs, SearchMode, SortKey};
use crate::model::{SearchHit, Snippet};
use anyhow::Result;
use rusqlite::Connection;

/// 决定查询策略。
pub fn decide_strategy(args: &SearchArgs) -> &'static str {
    if args.list {
        "browse"
    } else {
        let q = args.query.as_deref().unwrap_or("");
        match args.mode {
            SearchMode::Match => "match",
            SearchMode::Like => "like",
            SearchMode::Auto => {
                if q.chars().count() >= 3 {
                    "match"
                } else {
                    "like"
                }
            }
        }
    }
}

/// 将查询切成 3 字符 trigram，用空格连接成 AND 查询（适配 detail=none）。
/// 例：「铁路投资」→ `"铁路投" "路投资"`。
/// detail=none 不存位置、不支持短语查询，粗筛后再由 Rust 侧精确校验连续性。
fn fts_trigrams(q: &str) -> String {
    let chars: Vec<char> = q.chars().collect();
    if chars.len() < 3 {
        return format!("\"{}\"", q.replace('"', "\"\""));
    }
    let mut out = Vec::with_capacity(chars.len() - 2);
    for w in chars.windows(3) {
        let s: String = w.iter().collect();
        out.push(format!("\"{}\"", s.replace('"', "\"\"")));
    }
    out.join(" ")
}

/// 精确子串校验（ASCII 大小写不敏感），用于剔除 trigram AND 的假阳性。
fn contains_needle(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    if haystack.to_ascii_lowercase().contains(&needle.to_ascii_lowercase()) {
        return true;
    }
    false
}

/// LIKE 模式转义。
fn like_pattern(q: &str) -> String {
    format!(
        "%{}%",
        q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
    )
}

/// 搜索结果。
pub struct SearchOutcome {
    pub hits: Vec<SearchHit>,
    pub total: usize,
    pub partial: bool,
    pub strategy: String,
    pub warnings: Vec<String>,
}

/// 执行搜索。
pub fn search(conn: &Connection, args: &SearchArgs, snippet_chars: usize) -> Result<SearchOutcome> {
    let strategy = decide_strategy(args).to_string();
    let limit = args.limit;
    let offset = args.offset;

    match strategy.as_str() {
        "browse" => browse(conn, args, limit, offset, snippet_chars),
        "match" => match_search(conn, args, &strategy, limit, offset, snippet_chars),
        _ => like_search(conn, args, &strategy, limit, offset, snippet_chars),
    }
}

fn ext_filter_clause(args: &SearchArgs) -> (String, Vec<String>) {
    if args.exts.is_empty() {
        (String::new(), Vec::new())
    } else {
        let exts: Vec<String> = args
            .exts
            .iter()
            .map(|e| e.trim_start_matches('.').to_lowercase())
            .collect();
        let marks = vec!["?"; exts.len()].join(",");
        (format!(" AND f.file_ext IN ({})", marks), exts)
    }
}

fn root_filter_clause(args: &SearchArgs) -> (String, Vec<String>) {
    match &args.root {
        Some(r) => (
            " AND f.file_path LIKE ?".to_string(),
            vec![format!("{}%", r.trim_end_matches('/'))],
        ),
        None => (String::new(), Vec::new()),
    }
}

fn order_by(args: &SearchArgs, is_match: bool) -> &'static str {
    match args.sort {
        SortKey::Mtime => " ORDER BY f.file_mtime DESC",
        SortKey::Name => " ORDER BY f.file_name COLLATE NOCASE ASC",
        SortKey::Relevance if is_match => {
            " ORDER BY bm25(files_search, 2.0, 4.0, 1.0) ASC"
        }
        // 非 match 模式的 relevance 在 Rust 侧按命中数重排，SQL 这里只给稳定次序
        SortKey::Relevance => " ORDER BY f.file_mtime DESC",
    }
}

fn match_search(
    conn: &Connection,
    args: &SearchArgs,
    strategy: &str,
    limit: usize,
    offset: usize,
    snippet_chars: usize,
) -> Result<SearchOutcome> {
    let q = args.query.as_deref().unwrap_or("");
    let phrase = fts_trigrams(q);
    let (ext_clause, ext_vals) = ext_filter_clause(args);
    let (root_clause, root_vals) = root_filter_clause(args);
    let order = order_by(args, true);

    // 粗筛：detail=none 下 trigram AND 查询，取候选上限防止假阳性过多
    const CAND_CAP: usize = 20000;
    let sql = format!(
        "SELECT f.file_path, f.file_name, f.file_ext, f.file_size, f.file_mtime, \
                COALESCE(f.content_text,''), bm25(files_search, 2.0, 4.0, 1.0) AS score \
         FROM files_search s JOIN files f ON f.id=s.rowid \
         WHERE files_search MATCH ? {}{} {} LIMIT ?",
        ext_clause, root_clause, order
    );
    let mut query_params: Vec<&dyn rusqlite::ToSql> = vec![&phrase];
    for v in &ext_vals {
        query_params.push(v);
    }
    for v in &root_vals {
        query_params.push(v);
    }
    let cap = CAND_CAP as i64;
    query_params.push(&cap);

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(query_params.as_slice(), |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, f64>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, f64>(6)?,
        ))
    })?;

    // 精确校验：剔除 trigram 分散出现但并非连续子串的假阳性
    let mut verified: Vec<(SearchHit, f64)> = Vec::new();
    for row in rows {
        let (path, name, ext, size, mtime, body, score) = row?;
        if !contains_needle(&body, q) && !contains_needle(&name, q) && !contains_needle(&path, q) {
            continue;
        }
        let snips = make_snippets(&body, q, snippet_chars);
        let matches = snips.iter().map(|s| s.ranges.len()).sum();
        verified.push((
            SearchHit {
                path,
                name,
                ext,
                size: size as u64,
                mtime,
                score,
                matches,
                snippets: snips,
            },
            score,
        ));
    }
    let partial = verified.len() >= CAND_CAP;
    let total = verified.len();
    // 非 relevance 排序时在 Rust 侧重排（因精确校验在 SQL 之后）
    match args.sort {
        SortKey::Mtime => verified.sort_by(|a, b| b.0.mtime.partial_cmp(&a.0.mtime).unwrap_or(std::cmp::Ordering::Equal)),
        SortKey::Name => verified.sort_by(|a, b| a.0.name.to_lowercase().cmp(&b.0.name.to_lowercase())),
        SortKey::Relevance => {}
    }
    let hits = verified.into_iter().skip(offset).take(limit).map(|(h, _)| h).collect();

    Ok(SearchOutcome {
        hits,
        total,
        partial,
        strategy: strategy.to_string(),
        warnings: Vec::new(),
    })
}

fn like_search(
    conn: &Connection,
    args: &SearchArgs,
    strategy: &str,
    limit: usize,
    offset: usize,
    snippet_chars: usize,
) -> Result<SearchOutcome> {
    let q = args.query.as_deref().unwrap_or("");
    let pattern = like_pattern(q);
    let (ext_clause, ext_vals) = ext_filter_clause(args);
    let (root_clause, root_vals) = root_filter_clause(args);

    let sql = format!(
        "SELECT f.file_path, f.file_name, f.file_ext, f.file_size, f.file_mtime, \
                f.content_text \
         FROM files f WHERE 1=1 \
         AND (f.content_text LIKE ? ESCAPE '\\' OR f.file_name LIKE ? ESCAPE '\\') \
         {}{} {}",
        ext_clause,
        root_clause,
        order_by(args, false)
    );

    let mut p: Vec<&dyn rusqlite::ToSql> = vec![&pattern, &pattern];
    for v in &ext_vals {
        p.push(v);
    }
    for v in &root_vals {
        p.push(v);
    }

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(p.as_slice(), |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, f64>(4)?,
            r.get::<_, Option<String>>(5)?.unwrap_or_default(),
        ))
    })?;

    const CAND_CAP: usize = 5000;
    let mut all: Vec<(SearchHit, usize)> = Vec::new();
    for row in rows {
        let (path, name, ext, size, mtime, body) = row?;
        let snips = make_snippets(&body, q, snippet_chars);
        let matches = snips.iter().map(|s| s.ranges.len()).sum();
        let hit = SearchHit {
            path,
            name,
            ext,
            size: size as u64,
            mtime,
            score: 0.0,
            matches,
            snippets: snips,
        };
        all.push((hit, matches));
        if all.len() >= CAND_CAP {
            break;
        }
    }
    let partial = all.len() >= CAND_CAP;
    // 按命中次数降序（relevance 默认）
    if matches!(args.sort, SortKey::Relevance) {
        all.sort_by(|a, b| b.1.cmp(&a.1));
    }
    let total = all.len();
    let hits = all
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(h, _)| h)
        .collect();

    Ok(SearchOutcome {
        hits,
        total,
        partial,
        strategy: strategy.to_string(),
        warnings: Vec::new(),
    })
}

fn browse(
    conn: &Connection,
    args: &SearchArgs,
    limit: usize,
    offset: usize,
    snippet_chars: usize,
) -> Result<SearchOutcome> {
    let (ext_clause, ext_vals) = ext_filter_clause(args);
    let (root_clause, root_vals) = root_filter_clause(args);
    let total: usize = {
        let sql = format!(
            "SELECT count(*) FROM files f WHERE 1=1 {}{}",
            ext_clause, root_clause
        );
        let mut p: Vec<&dyn rusqlite::ToSql> = Vec::new();
        for v in &ext_vals {
            p.push(v);
        }
        for v in &root_vals {
            p.push(v);
        }
        conn.query_row(&sql, p.as_slice(), |r| r.get(0)).unwrap_or(0)
    };
    let order = order_by(args, false);
    let sql = format!(
        "SELECT f.file_path, f.file_name, f.file_ext, f.file_size, f.file_mtime, \
                COALESCE(f.content_text,'') \
         FROM files f WHERE 1=1 {}{} {} LIMIT ? OFFSET ?",
        ext_clause, root_clause, order
    );
    let mut p: Vec<&dyn rusqlite::ToSql> = Vec::new();
    for v in &ext_vals {
        p.push(v);
    }
    for v in &root_vals {
        p.push(v);
    }
    let lim = limit as i64;
    let off = offset as i64;
    p.push(&lim);
    p.push(&off);
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(p.as_slice(), |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, f64>(4)?,
            r.get::<_, String>(5)?,
        ))
    })?;
    let mut hits = Vec::new();
    for row in rows {
        let (path, name, ext, size, mtime, body) = row?;
        let text: String = body.chars().take(snippet_chars * 2).collect();
        hits.push(SearchHit {
            path,
            name,
            ext,
            size: size as u64,
            mtime,
            score: 0.0,
            matches: 0,
            snippets: vec![Snippet {
                text: text.clone(),
                ranges: Vec::new(),
            }],
        });
    }
    Ok(SearchOutcome {
        hits,
        total,
        partial: false,
        strategy: "browse".to_string(),
        warnings: Vec::new(),
    })
}

/// 生成 snippet：找全部命中位置 → 指数抽稀 → 至多 3 条。
fn make_snippets(body: &str, query: &str, radius: usize) -> Vec<Snippet> {
    if body.is_empty() {
        return Vec::new();
    }
    let folded = body.to_ascii_lowercase();
    let needle = query.to_ascii_lowercase();
    let mut positions: Vec<(usize, usize)> = Vec::new();
    let mut start = 0usize;
    while let Some(rel) = folded[start..].find(&needle) {
        let s = start + rel;
        let e = s + needle.len();
        positions.push((s, e));
        start = e;
        if start >= folded.len() {
            break;
        }
    }
    if positions.is_empty() {
        let preview: String = body.chars().take(radius * 2).collect();
        return vec![Snippet {
            text: preview,
            ranges: Vec::new(),
        }];
    }
    // 指数抽稀：保留首、末、以及间隔递增的位置，上限 64
    let cap = 64usize;
    let mut sampled = Vec::new();
    if positions.len() <= cap {
        sampled = positions.clone();
    } else {
        sampled.push(positions[0]);
        sampled.push(positions[positions.len() - 1]);
        let mut step = 1usize;
        let mut i = 1;
        while i < positions.len() - 1 && sampled.len() < cap {
            sampled.push(positions[i]);
            i += step;
            step += 1;
        }
    }
    sampled.sort();
    sampled.dedup();

    // 取首/中/末位置生成片段
    let picks: Vec<&(usize, usize)> = if sampled.len() <= 3 {
        sampled.iter().collect()
    } else {
        vec![
            &sampled[0],
            &sampled[sampled.len() / 2],
            &sampled[sampled.len() - 1],
        ]
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for &(s, e) in picks {
        let cs = body.floor_char_boundary(s.saturating_sub(radius));
        let ce = body.ceil_char_boundary((e + radius).min(body.len()));
        let mut text = String::new();
        if cs > 0 {
            text.push('…');
        }
        // 带 [[...]] 高亮标记的文本（可移植，不依赖 ANSI 或前端）
        text.push_str(&body[cs..s]);
        text.push_str("[[");
        text.push_str(&body[s..e]);
        text.push_str("]]");
        text.push_str(&body[e..ce]);
        if ce < body.len() {
            text.push('…');
        }
        if !seen.insert(text.clone()) {
            continue;
        }
        let offset = if cs > 0 { 1 } else { 0 };
        // ranges 给出原始（无标记）文本中的字节偏移
        let ranges = sampled
            .iter()
            .filter(|(ss, _)| *ss >= cs && *ss < ce)
            .map(|(ss, ee)| [ss - cs + offset, ee - cs + offset])
            .collect();
        out.push(Snippet { text, ranges });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_use_positional_params() {
        let conn = Connection::open_in_memory().unwrap();
        crate::index::init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO files(file_path,file_name,file_ext,file_size,file_mtime,content_text,error) \
             VALUES ('d:/docs/a.txt','a.txt','txt',10,1.0,'铁路投资系统',NULL)",
            [],
        )
        .unwrap();
        let base = SearchArgs {
            query: None,
            limit: 20,
            offset: 0,
            exts: vec!["txt".to_string()],
            root: Some("d:/docs".to_string()),
            sort: SortKey::Relevance,
            mode: SearchMode::Auto,
            snippet_chars: 60,
            list: false,
        };
        let mut a = base.clone();
        a.query = Some("铁路投资系统".to_string());
        assert_eq!(match_search(&conn, &a, "match", 20, 0, 60).unwrap().total, 1);

        let mut b = base.clone();
        b.query = Some("铁路".to_string());
        assert_eq!(like_search(&conn, &b, "like", 20, 0, 60).unwrap().total, 1);

        let c = base;
        assert_eq!(browse(&conn, &c, 20, 0, 60).unwrap().total, 1);
    }
}
