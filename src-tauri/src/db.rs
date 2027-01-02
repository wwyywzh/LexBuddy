use anyhow::{bail, Context, Result};
use chrono::Utc;
use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use crate::mdx::parser::{
    extract_mdx_link_target, parse_mdict_index, read_mdx_entry_html, read_record_bytes,
    rewrite_mdx_html, RecordBlockMeta,
};
use crate::paths::{normalize_path, AppPaths};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DictionaryInfo {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub mdx_path: String,
    pub mdd_count: usize,
    pub is_relative: bool,
    pub enabled: bool,
    pub sort_order: i64,
    pub entry_count: i64,
    pub file_size: i64,
    pub indexed_at: String,
    pub file_exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuggestionItem {
    pub word: String,
    pub dict_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DefinitionResult {
    pub dict_id: i64,
    pub dict_name: String,
    pub word: String,
    pub redirected_from: Option<String>,
    pub html: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryItem {
    pub word: String,
    pub count: i64,
    pub last_looked_up: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VocabItem {
    pub word: String,
    pub note: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VocabImportResult {
    pub added: usize,
    pub skipped: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MddMeta {
    stored_path: String,
    is_relative: bool,
    record_blocks: Vec<RecordBlockMeta>,
}

pub struct Database {
    write_conn: Mutex<Connection>,
    read_conn: Mutex<Connection>,
    paths: AppPaths,
}

impl Database {
    pub fn open(paths: AppPaths) -> Result<Self> {
        let write_conn = Connection::open(&paths.db_path)
            .with_context(|| format!("Failed to open SQLite DB at {}", paths.db_path.display()))?;
        write_conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA temp_store = MEMORY;
            PRAGMA busy_timeout = 5000;

            CREATE TABLE IF NOT EXISTS dictionaries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                mdx_path TEXT NOT NULL UNIQUE,
                is_relative INTEGER NOT NULL DEFAULT 0,
                encoding TEXT NOT NULL DEFAULT 'UTF-8',
                record_blocks_json TEXT NOT NULL,
                mdd_meta_json TEXT NOT NULL DEFAULT '[]',
                enabled INTEGER NOT NULL DEFAULT 1,
                sort_order INTEGER NOT NULL DEFAULT 0,
                entry_count INTEGER NOT NULL DEFAULT 0,
                file_size INTEGER NOT NULL DEFAULT 0,
                indexed_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                dict_id INTEGER NOT NULL REFERENCES dictionaries(id) ON DELETE CASCADE,
                word TEXT NOT NULL,
                word_lower TEXT NOT NULL,
                record_offset INTEGER NOT NULL,
                record_length INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_entries_word_lower ON entries(word_lower, dict_id);
            CREATE INDEX IF NOT EXISTS idx_entries_dict_id ON entries(dict_id);

            CREATE TABLE IF NOT EXISTS mdd_resources (
                dict_id INTEGER NOT NULL REFERENCES dictionaries(id) ON DELETE CASCADE,
                mdd_index INTEGER NOT NULL,
                key_lower TEXT NOT NULL,
                record_offset INTEGER NOT NULL,
                record_length INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_mdd_lookup ON mdd_resources(dict_id, key_lower);

            CREATE TABLE IF NOT EXISTS history (
                word TEXT PRIMARY KEY,
                count INTEGER NOT NULL DEFAULT 1,
                last_looked_up TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS vocab (
                word TEXT PRIMARY KEY,
                note TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS ai_cache (
                query_key TEXT PRIMARY KEY,
                query_text TEXT NOT NULL,
                model TEXT NOT NULL,
                response_md TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS online_dict_cache (
                source_id TEXT NOT NULL,
                word_lower TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                created_at TEXT NOT NULL,
                PRIMARY KEY (source_id, word_lower)
            );
            ",
        )?;

        let read_conn = Connection::open_with_flags(
            &paths.db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .with_context(|| format!("Failed to open read-only SQLite DB at {}", paths.db_path.display()))?;
        read_conn.execute_batch(
            "
            PRAGMA query_only = ON;
            PRAGMA temp_store = MEMORY;
            PRAGMA busy_timeout = 5000;
            ",
        )?;

        Ok(Self {
            write_conn: Mutex::new(write_conn),
            read_conn: Mutex::new(read_conn),
            paths,
        })
    }

    /// Discover companion `.mdd` files (e.g., `foo.mdd`, `foo.1.mdd`, `foo.2.mdd`, ...) next to an `.mdx`.
    /// Case-insensitive on filename/extension and unbounded in part count.
    fn find_companion_mdds(mdx_path: &Path) -> Vec<PathBuf> {
        let Some(parent) = mdx_path.parent() else {
            return Vec::new();
        };
        let Some(stem) = mdx_path.file_stem().and_then(|s| s.to_str()) else {
            return Vec::new();
        };
        let stem_lower = stem.to_lowercase();
        let primary_name = format!("{}.mdd", stem_lower);
        let numbered_prefix = format!("{}.", stem_lower);

        let mut matched: Vec<(usize, PathBuf)> = Vec::new();
        if let Ok(entries) = fs::read_dir(parent) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let fname_lower = fname.to_lowercase();
                if fname_lower == primary_name {
                    matched.push((0, p));
                } else if let Some(rest) = fname_lower
                    .strip_prefix(&numbered_prefix)
                    .and_then(|s| s.strip_suffix(".mdd"))
                {
                    if let Ok(part_num) = rest.parse::<usize>() {
                        if part_num >= 1 {
                            matched.push((part_num, p));
                        }
                    }
                }
            }
        }
        matched.sort_by_key(|(num, _)| *num);
        matched.into_iter().map(|(_, p)| p).collect()
    }

    /// Import an `.mdx` dictionary (and any companion `.mdd` files) into the SQLite index.
    pub fn import_mdx(&self, mdx_path: &Path) -> Result<DictionaryInfo> {
        if !mdx_path.is_file() {
            bail!("File does not exist: {}", mdx_path.display());
        }
        let abs_mdx = fs::canonicalize(mdx_path)
            .map(|p| normalize_path(&p))
            .unwrap_or_else(|_| normalize_path(mdx_path));
        let (stored_mdx, is_relative) = self.paths.to_stored_path(&abs_mdx);
        let file_size = fs::metadata(&abs_mdx).map(|m| m.len() as i64).unwrap_or(0);

        let parsed = parse_mdict_index(&abs_mdx, false)?;
        let record_blocks_json = serde_json::to_string(&parsed.record_blocks)?;

        // Parse companion MDD files (use actual `mdd_metas` index so skipped/broken MDDs never cause index drift)
        let companion_mdds = Self::find_companion_mdds(&abs_mdx);
        let mut mdd_metas: Vec<MddMeta> = Vec::new();
        let mut mdd_entries_all: Vec<(usize, Vec<crate::mdx::parser::IndexedKeyEntry>)> = Vec::new();
        for mdd_path in &companion_mdds {
            if let Ok(mdd_parsed) = parse_mdict_index(mdd_path, true) {
                let (mdd_stored, mdd_rel) = self.paths.to_stored_path(mdd_path);
                let meta_idx = mdd_metas.len();
                mdd_metas.push(MddMeta {
                    stored_path: mdd_stored,
                    is_relative: mdd_rel,
                    record_blocks: mdd_parsed.record_blocks,
                });
                mdd_entries_all.push((meta_idx, mdd_parsed.entries));
            }
        }
        let mdd_meta_json = serde_json::to_string(&mdd_metas)?;

        let mut conn = self.write_conn.lock().unwrap();
        let tx = conn.transaction()?;

        // Re-importing the same path keeps its existing id, sort_order, and enabled state.
        let existing_row: Option<(i64, i64, i64)> = tx
            .query_row(
                "SELECT id, sort_order, enabled FROM dictionaries WHERE mdx_path = ?1",
                params![stored_mdx],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .ok();

        let actual_entry_count = parsed
            .entries
            .iter()
            .filter(|e| !e.key.trim().is_empty())
            .count() as i64;

        let now = Utc::now().to_rfc3339();
        let (dict_id, effective_order, effective_enabled) = if let Some((old_id, old_order, old_enabled)) = existing_row {
            tx.execute("DELETE FROM entries WHERE dict_id = ?1", params![old_id])?;
            tx.execute("DELETE FROM mdd_resources WHERE dict_id = ?1", params![old_id])?;
            tx.execute(
                "UPDATE dictionaries SET
                    name = ?1, description = ?2, is_relative = ?3, encoding = ?4,
                    record_blocks_json = ?5, mdd_meta_json = ?6, entry_count = ?7,
                    file_size = ?8, indexed_at = ?9
                 WHERE id = ?10",
                params![
                    parsed.header.title,
                    parsed.header.description,
                    if is_relative { 1 } else { 0 },
                    parsed.header.encoding,
                    record_blocks_json,
                    mdd_meta_json,
                    actual_entry_count,
                    file_size,
                    now,
                    old_id
                ],
            )?;
            (old_id, old_order, old_enabled != 0)
        } else {
            let next_order: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM dictionaries",
                    [],
                    |row| row.get(0),
                )
                .unwrap_or(0);
            tx.execute(
                "INSERT INTO dictionaries (
                    name, description, mdx_path, is_relative, encoding,
                    record_blocks_json, mdd_meta_json, enabled, sort_order,
                    entry_count, file_size, indexed_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, ?9, ?10, ?11)",
                params![
                    parsed.header.title,
                    parsed.header.description,
                    stored_mdx,
                    if is_relative { 1 } else { 0 },
                    parsed.header.encoding,
                    record_blocks_json,
                    mdd_meta_json,
                    next_order,
                    actual_entry_count,
                    file_size,
                    now
                ],
            )?;
            (tx.last_insert_rowid(), next_order, true)
        };

        {
            let mut stmt = tx.prepare(
                "INSERT INTO entries (dict_id, word, word_lower, record_offset, record_length)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for entry in &parsed.entries {
                let trimmed = entry.key.trim();
                if trimmed.is_empty() {
                    continue;
                }
                stmt.execute(params![
                    dict_id,
                    trimmed,
                    trimmed.to_lowercase(),
                    entry.offset as i64,
                    entry.length as i64
                ])?;
            }
        }

        if !mdd_entries_all.is_empty() {
            let mut stmt = tx.prepare(
                "INSERT INTO mdd_resources (dict_id, mdd_index, key_lower, record_offset, record_length)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (mdd_idx, entries) in mdd_entries_all {
                for entry in entries {
                    let norm_key = normalize_mdd_key(&entry.key);
                    stmt.execute(params![
                        dict_id,
                        mdd_idx as i64,
                        norm_key,
                        entry.offset as i64,
                        entry.length as i64
                    ])?;
                }
            }
        }

        tx.commit()?;
        crate::mdx::parser::clear_block_cache();

        Ok(DictionaryInfo {
            id: dict_id,
            name: parsed.header.title,
            description: parsed.header.description,
            mdx_path: stored_mdx,
            mdd_count: mdd_metas.len(),
            is_relative,
            enabled: effective_enabled,
            sort_order: effective_order,
            entry_count: actual_entry_count,
            file_size,
            indexed_at: now,
            file_exists: true,
        })
    }

    /// Scan the portable `dicts/` directory and auto-import any `.mdx` files not yet indexed.
    pub fn scan_local_dicts_dir(&self) -> Vec<DictionaryInfo> {
        let mut imported = Vec::new();
        let norm_key = |s: &str| -> String {
            if cfg!(windows) {
                s.to_ascii_lowercase()
            } else {
                s.to_string()
            }
        };
        let existing_paths: HashSet<String> = self
            .list_dictionaries()
            .unwrap_or_default()
            .into_iter()
            .map(|d| norm_key(&d.mdx_path))
            .collect();

        if let Ok(entries) = fs::read_dir(&self.paths.local_dicts_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("mdx"))
                        .unwrap_or(false)
                {
                    let abs = fs::canonicalize(&p)
                        .map(|c| normalize_path(&c))
                        .unwrap_or_else(|_| normalize_path(&p));
                    let (stored, _) = self.paths.to_stored_path(&abs);
                    if !existing_paths.contains(&norm_key(&stored)) {
                        if let Ok(info) = self.import_mdx(&abs) {
                            imported.push(info);
                        }
                    }
                }
            }
        }
        imported
    }

    pub fn list_dictionaries(&self) -> Result<Vec<DictionaryInfo>> {
        let conn = self.read_conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, description, mdx_path, mdd_meta_json, is_relative,
                    enabled, sort_order, entry_count, file_size, indexed_at
             FROM dictionaries ORDER BY sort_order ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let mdx_path: String = row.get(3)?;
            let mdd_json: String = row.get(4)?;
            let is_relative: i64 = row.get(5)?;
            let mdd_count = serde_json::from_str::<Vec<MddMeta>>(&mdd_json)
                .map(|v| v.len())
                .unwrap_or(0);
            let resolved = self.paths.resolve_stored_path(&mdx_path, is_relative != 0);
            Ok(DictionaryInfo {
                id: row.get(0)?,
                name: row.get(1)?,
                description: row.get(2)?,
                mdx_path,
                mdd_count,
                is_relative: is_relative != 0,
                enabled: row.get::<_, i64>(6)? != 0,
                sort_order: row.get(7)?,
                entry_count: row.get(8)?,
                file_size: row.get(9)?,
                indexed_at: row.get(10)?,
                file_exists: resolved.is_file(),
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn set_dictionary_enabled(&self, dict_id: i64, enabled: bool) -> Result<()> {
        let conn = self.write_conn.lock().unwrap();
        conn.execute(
            "UPDATE dictionaries SET enabled = ?1 WHERE id = ?2",
            params![if enabled { 1 } else { 0 }, dict_id],
        )?;
        Ok(())
    }

    pub fn delete_dictionary(&self, dict_id: i64) -> Result<()> {
        let conn = self.write_conn.lock().unwrap();
        conn.execute("DELETE FROM dictionaries WHERE id = ?1", params![dict_id])?;
        Ok(())
    }

    pub fn reorder_dictionaries(&self, ordered_ids: &[i64]) -> Result<()> {
        let mut conn = self.write_conn.lock().unwrap();
        let tx = conn.transaction()?;
        for (idx, id) in ordered_ids.iter().enumerate() {
            tx.execute(
                "UPDATE dictionaries SET sort_order = ?1 WHERE id = ?2",
                params![idx as i64, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Fast prefix suggestion search across enabled dictionaries (WAL concurrent read).
    /// Scans in index order (`idx_entries_word_lower`) with a bounded SQL LIMIT to avoid
    /// full-range temp B-tree sorts on 1-2 character prefixes, then refines ranking in memory.
    pub fn suggest_words(&self, query: &str, limit: usize) -> Result<Vec<SuggestionItem>> {
        let q = query.trim().to_lowercase();
        if q.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let upper_bound = format!("{}\u{10FFFF}", q);
        let conn = self.read_conn.lock().unwrap();

        // Pass 1: pure single-word matches (no spaces/hyphens) so short prefixes like "go"
        // surface "good"/"gold" instead of being crowded out by "go ahead"/"go back" phrases.
        let pure_fetch_limit = (limit.saturating_mul(8)).clamp(64, 384) as i64;
        let mut stmt = conn.prepare(
            "SELECT e.word_lower, MIN(e.word) AS display_word, COUNT(DISTINCT e.dict_id) AS cnt
             FROM entries e
             INNER JOIN dictionaries d ON d.id = e.dict_id AND d.enabled = 1
             WHERE e.word_lower >= ?1 AND e.word_lower < ?2
               AND instr(e.word_lower, ' ') = 0 AND instr(e.word_lower, '-') = 0
             GROUP BY e.word_lower
             ORDER BY e.word_lower ASC
             LIMIT ?3",
        )?;
        let mut candidates: Vec<(String, SuggestionItem)> = stmt
            .query_map(params![q, upper_bound, pure_fetch_limit], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    SuggestionItem {
                        word: row.get(1)?,
                        dict_count: row.get(2)?,
                    },
                ))
            })?
            .filter_map(|r| r.ok())
            .collect();

        // Pass 2 (if single words didn't fill the list): include phrases/hyphenated entries too.
        if candidates.len() < limit {
            let fetch_limit = (limit.saturating_mul(4)).max(limit).min(200) as i64;
            let mut stmt_all = conn.prepare(
                "SELECT e.word_lower, MIN(e.word) AS display_word, COUNT(DISTINCT e.dict_id) AS cnt
                 FROM entries e
                 INNER JOIN dictionaries d ON d.id = e.dict_id AND d.enabled = 1
                 WHERE e.word_lower >= ?1 AND e.word_lower < ?2
                 GROUP BY e.word_lower
                 ORDER BY e.word_lower ASC
                 LIMIT ?3",
            )?;
            let extra: Vec<(String, SuggestionItem)> = stmt_all
                .query_map(params![q, upper_bound, fetch_limit], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        SuggestionItem {
                            word: row.get(1)?,
                            dict_count: row.get(2)?,
                        },
                    ))
                })?
                .filter_map(|r| r.ok())
                .collect();
            for (low, item) in extra {
                if !candidates.iter().any(|(existing, _)| existing == &low) {
                    candidates.push((low, item));
                }
            }
        }

        candidates.sort_by(|(a_low, _), (b_low, _)| {
            let a_exact = a_low != &q;
            let b_exact = b_low != &q;
            a_exact
                .cmp(&b_exact)
                .then_with(|| a_low.chars().count().cmp(&b_low.chars().count()))
                .then_with(|| a_low.cmp(b_low))
        });
        candidates.truncate(limit);
        Ok(candidates.into_iter().map(|(_, item)| item).collect())
    }

    /// Look up a word across all enabled dictionaries, resolving ALL duplicate keys and
    /// `@@@LINK=` redirects cleanly with cycle detection and record deduplication.
    pub fn lookup_word(&self, word: &str) -> Result<Vec<DefinitionResult>> {
        self.lookup_word_with_options(word, true)
    }

    pub fn lookup_word_with_options(
        &self,
        word: &str,
        record_history: bool,
    ) -> Result<Vec<DefinitionResult>> {
        let trimmed = word.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let lower = trimmed.to_lowercase();

        // Query enabled dictionary metadata via read_conn (never blocked by imports)
        let dict_rows: Vec<(i64, String, String, bool, String, String)> = {
            let conn = self.read_conn.lock().unwrap();
            let mut stmt = conn.prepare(
                "SELECT id, name, mdx_path, is_relative, encoding, record_blocks_json
                 FROM dictionaries WHERE enabled = 1 ORDER BY sort_order ASC, id ASC",
            )?;
            let iter = stmt.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, i64>(3)? != 0,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?;
            iter.filter_map(|r| r.ok()).collect()
        };

        let mut results = Vec::new();
        for (dict_id, dict_name, stored_path, is_rel, encoding, blocks_json) in dict_rows {
            let abs_path = self.paths.resolve_stored_path(&stored_path, is_rel);
            if !abs_path.is_file() {
                continue;
            }
            let record_blocks: Vec<RecordBlockMeta> =
                serde_json::from_str(&blocks_json).unwrap_or_default();

            let mut queue: VecDeque<(String, usize, Option<String>)> = VecDeque::new();
            queue.push_back((lower.clone(), 0, None));
            let mut visited_queries: HashSet<String> = HashSet::new();
            visited_queries.insert(lower.clone());
            let mut seen_records: HashSet<(u64, u64)> = HashSet::new();

            let mut primary_word: Option<String> = None;
            let mut primary_redirect: Option<String> = None;
            let mut html_parts: Vec<String> = Vec::new();

            while let Some((current_query, hop, redir_from)) = queue.pop_front() {
                let hits: Vec<(String, u64, u64)> = {
                    let conn = self.read_conn.lock().unwrap();
                    let mut stmt = conn.prepare(
                        "SELECT word, record_offset, record_length
                         FROM entries
                         WHERE dict_id = ?1 AND word_lower = ?2
                         ORDER BY id ASC",
                    )?;
                    let iter = stmt.query_map(params![dict_id, current_query], |r| {
                        Ok((
                            r.get(0)?,
                            r.get::<_, i64>(1)? as u64,
                            r.get::<_, i64>(2)? as u64,
                        ))
                    })?;
                    iter.filter_map(|r| r.ok()).collect()
                };

                for (matched_word, offset, length) in hits {
                    if !seen_records.insert((offset, length)) {
                        continue;
                    }
                    let Ok(raw_html) =
                        read_mdx_entry_html(&abs_path, &record_blocks, &encoding, offset, length)
                    else {
                        continue;
                    };

                    if let Some(target) = extract_mdx_link_target(&raw_html) {
                        if hop < 4 {
                            let next_lower = target.to_lowercase();
                            if visited_queries.insert(next_lower.clone()) {
                                let next_redir = redir_from.clone().or(Some(matched_word));
                                queue.push_back((next_lower, hop + 1, next_redir));
                            }
                        }
                        continue;
                    }

                    if primary_word.is_none() {
                        primary_word = Some(matched_word);
                        primary_redirect = redir_from.clone();
                    }
                    html_parts.push(rewrite_mdx_html(&raw_html, dict_id));
                }
            }

            if !html_parts.is_empty() {
                let combined_html = html_parts.join("\n<hr class=\"lex-entry-sep\" />\n");
                results.push(DefinitionResult {
                    dict_id,
                    dict_name,
                    word: primary_word.unwrap_or_else(|| trimmed.to_string()),
                    redirected_from: primary_redirect,
                    html: combined_html,
                });
            }
        }

        // Record in lookup history (strictly non-blocking so imports holding write_conn never stall lookups)
        if record_history && !trimmed.is_empty() {
            self.record_history_nonblocking(trimmed);
        }

        Ok(results)
    }

    /// Read a static asset (`.css`, `.png`, `.mp3`, etc.) from a dictionary's `.mdd` archive,
    /// or fall back to a loose file residing strictly inside the same folder as the `.mdx`.
    pub fn read_mdd_resource(&self, dict_id: i64, resource_path: &str) -> Result<Option<(Vec<u8>, String)>> {
        let norm_key = normalize_mdd_key(resource_path);

        let (mdx_stored, mdx_rel, mdd_meta_json, mdd_hit): (String, bool, String, Option<(usize, u64, u64)>) = {
            let conn = self.read_conn.lock().unwrap();
            let (mdx_stored, mdx_rel_i, mdd_json): (String, i64, String) = conn.query_row(
                "SELECT mdx_path, is_relative, mdd_meta_json FROM dictionaries WHERE id = ?1",
                params![dict_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let hit = conn
                .query_row(
                    "SELECT mdd_index, record_offset, record_length
                     FROM mdd_resources
                     WHERE dict_id = ?1 AND key_lower = ?2
                     LIMIT 1",
                    params![dict_id, norm_key],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)? as usize,
                            r.get::<_, i64>(1)? as u64,
                            r.get::<_, i64>(2)? as u64,
                        ))
                    },
                )
                .ok();
            (mdx_stored, mdx_rel_i != 0, mdd_json, hit)
        };

        let mime = guess_mime_type(resource_path).to_string();

        if let Some((mdd_idx, offset, length)) = mdd_hit {
            let mdd_metas: Vec<MddMeta> = serde_json::from_str(&mdd_meta_json).unwrap_or_default();
            if let Some(meta) = mdd_metas.get(mdd_idx) {
                let mdd_abs = self
                    .paths
                    .resolve_stored_path(&meta.stored_path, meta.is_relative);
                if mdd_abs.is_file() {
                    let bytes = read_record_bytes(&mdd_abs, &meta.record_blocks, offset, length)?;
                    return Ok(Some((bytes, mime)));
                }
            }
        }

        // Fallback: loose static asset file next to the `.mdx` (restricted to safe asset extensions)
        let mdx_abs = self.paths.resolve_stored_path(&mdx_stored, mdx_rel);
        if let Some(parent) = mdx_abs.parent() {
            if let Some(safe_rel) = safe_relative_subpath(resource_path) {
                let candidate = parent.join(safe_rel);
                if candidate.is_file() && is_allowed_loose_asset(&candidate) {
                    if let (Ok(canon_parent), Ok(canon_cand)) =
                        (fs::canonicalize(parent), fs::canonicalize(&candidate))
                    {
                        if normalize_path(&canon_cand).starts_with(normalize_path(&canon_parent)) {
                            let bytes = fs::read(&canon_cand)?;
                            return Ok(Some((bytes, mime)));
                        }
                    }
                }
            }
        }

        Ok(None)
    }

    pub fn record_history(&self, word: &str) -> Result<()> {
        let conn = self.write_conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO history (word, count, last_looked_up) VALUES (?1, 1, ?2)
             ON CONFLICT(word) DO UPDATE SET count = count + 1, last_looked_up = ?2",
            params![word, now],
        )?;
        Ok(())
    }

    pub fn record_history_nonblocking(&self, word: &str) {
        if let Ok(conn) = self.write_conn.try_lock() {
            let now = Utc::now().to_rfc3339();
            let _ = conn.execute(
                "INSERT INTO history (word, count, last_looked_up) VALUES (?1, 1, ?2)
                 ON CONFLICT(word) DO UPDATE SET count = count + 1, last_looked_up = ?2",
                params![word, now],
            );
        }
    }

    pub fn get_history(&self, limit: usize) -> Result<Vec<HistoryItem>> {
        let conn = self.read_conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT word, count, last_looked_up FROM history ORDER BY last_looked_up DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(HistoryItem {
                word: r.get(0)?,
                count: r.get(1)?,
                last_looked_up: r.get(2)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn clear_history(&self) -> Result<()> {
        let conn = self.write_conn.lock().unwrap();
        conn.execute("DELETE FROM history", [])?;
        Ok(())
    }

    pub fn toggle_vocab(&self, word: &str, note: &str) -> Result<bool> {
        let conn = self.write_conn.lock().unwrap();
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM vocab WHERE word = ?1)",
                params![word],
                |r| r.get(0),
            )
            .unwrap_or(false);
        if exists {
            conn.execute("DELETE FROM vocab WHERE word = ?1", params![word])?;
            Ok(false)
        } else {
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO vocab (word, note, created_at) VALUES (?1, ?2, ?3)",
                params![word, note, now],
            )?;
            Ok(true)
        }
    }

    pub fn list_vocab(&self) -> Result<Vec<VocabItem>> {
        let conn = self.read_conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT word, note, created_at FROM vocab ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(VocabItem {
                word: r.get(0)?,
                note: r.get(1)?,
                created_at: r.get(2)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// Export all vocabulary items to `.json`, `.csv`, or `.txt` based on file extension.
    pub fn export_vocab_to_file(&self, path: &Path) -> Result<usize> {
        let items = self.list_vocab()?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "txt".to_string());

        let content = match ext.as_str() {
            "json" => serde_json::to_string_pretty(&items)?,
            "csv" => {
                let mut out = String::from("\u{FEFF}word,note,created_at\r\n");
                for item in &items {
                    out.push_str(&csv_escape_field(&item.word));
                    out.push(',');
                    out.push_str(&csv_escape_field(&item.note));
                    out.push(',');
                    out.push_str(&csv_escape_field(&item.created_at));
                    out.push_str("\r\n");
                }
                out
            }
            _ => {
                let mut out = String::new();
                for item in &items {
                    let clean_note = item.note.replace(['\r', '\n', '\t'], " ");
                    let clean_note = clean_note.trim();
                    if clean_note.is_empty() {
                        out.push_str(&item.word);
                    } else {
                        out.push_str(&item.word);
                        out.push('\t');
                        out.push_str(clean_note);
                    }
                    out.push('\n');
                }
                out
            }
        };

        fs::write(path, content.as_bytes())
            .with_context(|| format!("写入生词导出文件失败: {}", path.display()))?;
        Ok(items.len())
    }

    /// Import vocabulary items from `.json`, `.csv`, or `.txt` with case-insensitive deduplication.
    pub fn import_vocab_from_file(&self, path: &Path) -> Result<VocabImportResult> {
        if !path.is_file() {
            bail!("文件不存在: {}", path.display());
        }
        let meta = fs::metadata(path)?;
        const MAX_VOCAB_IMPORT_BYTES: u64 = 16 * 1024 * 1024;
        if meta.len() > MAX_VOCAB_IMPORT_BYTES {
            bail!("生词文件过大（超过 16 MB），请选择 .txt / .csv / .json 生词表文件");
        }
        let raw_bytes = fs::read(path)
            .with_context(|| format!("读取生词文件失败: {}", path.display()))?;
        let text = decode_vocab_text(&raw_bytes);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        let parsed_items = parse_vocab_import_text(&text, &ext)?;
        if parsed_items.is_empty() {
            let total = self.list_vocab().map(|v| v.len()).unwrap_or(0);
            return Ok(VocabImportResult {
                added: 0,
                skipped: 0,
                total,
            });
        }

        let mut conn = self.write_conn.lock().unwrap();
        let tx = conn.transaction()?;

        let mut existing_lower: HashSet<String> = {
            let mut stmt = tx.prepare("SELECT word FROM vocab")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.filter_map(|r| r.ok())
                .map(|w| w.trim().to_lowercase())
                .collect()
        };

        let now = Utc::now().to_rfc3339();
        let mut added = 0usize;
        let mut skipped = 0usize;

        {
            let mut insert_stmt = tx.prepare(
                "INSERT INTO vocab (word, note, created_at) VALUES (?1, ?2, ?3)",
            )?;
            for item in parsed_items {
                let word = item.word.trim().to_string();
                if word.is_empty() {
                    continue;
                }
                let lower = word.to_lowercase();
                if !existing_lower.insert(lower) {
                    skipped += 1;
                    continue;
                }
                let created = if item.created_at.trim().is_empty() {
                    now.clone()
                } else {
                    item.created_at.trim().to_string()
                };
                insert_stmt.execute(params![word, item.note.trim(), created])?;
                added += 1;
            }
        }

        let total: i64 = tx.query_row("SELECT COUNT(*) FROM vocab", [], |r| r.get(0))?;
        tx.commit()?;

        Ok(VocabImportResult {
            added,
            skipped,
            total: total.max(0) as usize,
        })
    }

    pub fn get_ai_cache(&self, query_key: &str) -> Option<String> {
        let conn = self.read_conn.lock().unwrap();
        conn.query_row(
            "SELECT response_md FROM ai_cache WHERE query_key = ?1",
            params![query_key],
            |r| r.get(0),
        )
        .ok()
    }

    pub fn put_ai_cache(&self, query_key: &str, query_text: &str, model: &str, response_md: &str) -> Result<()> {
        let conn = self.write_conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO ai_cache (query_key, query_text, model, response_md, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(query_key) DO UPDATE SET response_md = ?4, model = ?3, created_at = ?5",
            params![query_key, query_text, model, response_md, now],
        )?;
        Ok(())
    }

    pub fn clear_ai_cache(&self) -> Result<()> {
        let conn = self.write_conn.lock().unwrap();
        conn.execute("DELETE FROM ai_cache", [])?;
        Ok(())
    }

    pub fn get_online_dict_cache(&self, source_id: &str, word_lower: &str) -> Option<String> {
        let conn = self.read_conn.lock().unwrap();
        match conn.query_row(
            "SELECT payload_json FROM online_dict_cache WHERE source_id = ?1 AND word_lower = ?2",
            params![source_id, word_lower],
            |r| r.get(0),
        ) {
            Ok(v) => Some(v),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => {
                eprintln!("[LexBuddy] get_online_dict_cache error: {}", e);
                None
            }
        }
    }

    pub fn put_online_dict_cache(
        &self,
        source_id: &str,
        word_lower: &str,
        payload_json: &str,
    ) -> Result<()> {
        let conn = self.write_conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO online_dict_cache (source_id, word_lower, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(source_id, word_lower) DO UPDATE SET payload_json = ?3, created_at = ?4",
            params![source_id, word_lower, payload_json, now],
        )?;
        Ok(())
    }

    pub fn clear_online_dict_cache(&self) -> Result<()> {
        let conn = self.write_conn.lock().unwrap();
        conn.execute("DELETE FROM online_dict_cache", [])?;
        Ok(())
    }
}

fn csv_escape_field(val: &str) -> String {
    // Mitigate spreadsheet formula injection when opened in Excel/WPS.
    let guarded = if val
        .trim_start()
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '=' | '+' | '-' | '@'))
    {
        format!("'{}", val)
    } else {
        val.to_string()
    };
    if guarded.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

fn decode_vocab_text(bytes: &[u8]) -> String {
    let raw = match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => {
            let (cow, _, _) = encoding_rs::GBK.decode(bytes);
            cow.into_owned()
        }
    };
    raw.trim_start_matches('\u{FEFF}').to_string()
}

#[derive(Debug, Deserialize)]
struct JsonVocabEntry {
    word: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    created_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum JsonVocabShape {
    Items(Vec<JsonVocabEntry>),
    Words(Vec<String>),
    Wrapped { vocab: Vec<JsonVocabEntry> },
}

fn parse_csv_rows(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut current_row = Vec::new();
    let mut current_cell = String::new();
    let mut chars = text.chars().peekable();
    let mut in_quotes = false;

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    current_cell.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                current_cell.push(c);
            }
        } else {
            match c {
                '"' if current_cell.is_empty() => {
                    in_quotes = true;
                }
                ',' => {
                    current_row.push(std::mem::take(&mut current_cell));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    current_row.push(std::mem::take(&mut current_cell));
                    rows.push(std::mem::take(&mut current_row));
                }
                '\n' => {
                    current_row.push(std::mem::take(&mut current_cell));
                    rows.push(std::mem::take(&mut current_row));
                }
                _ => current_cell.push(c),
            }
        }
    }
    if !current_cell.is_empty() || !current_row.is_empty() {
        current_row.push(current_cell);
        rows.push(current_row);
    }
    rows
}

fn parse_vocab_import_text(text: &str, ext: &str) -> Result<Vec<VocabItem>> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    if ext == "json" || trimmed.starts_with('[') || trimmed.starts_with('{') {
        if let Ok(shape) = serde_json::from_str::<JsonVocabShape>(trimmed) {
            let items = match shape {
                JsonVocabShape::Items(list) | JsonVocabShape::Wrapped { vocab: list } => list
                    .into_iter()
                    .map(|e| VocabItem {
                        word: e.word,
                        note: e.note,
                        created_at: e.created_at,
                    })
                    .collect(),
                JsonVocabShape::Words(words) => words
                    .into_iter()
                    .map(|w| VocabItem {
                        word: w,
                        note: String::new(),
                        created_at: String::new(),
                    })
                    .collect(),
            };
            return Ok(items);
        }
        if ext == "json" {
            bail!("JSON 格式无效，请确认文件为生词数组或 LexBuddy 导出的 JSON 备份");
        }
    }

    if ext == "csv" {
        let rows = parse_csv_rows(trimmed);
        let mut items = Vec::new();
        for (idx, row) in rows.into_iter().enumerate() {
            let word = row.first().map(|s| s.trim()).unwrap_or("");
            if word.is_empty() {
                continue;
            }
            if idx == 0 && (word.eq_ignore_ascii_case("word") || word == "单词") {
                let col1_header = row
                    .get(1)
                    .map(|s| {
                        let s = s.trim().to_ascii_lowercase();
                        matches!(
                            s.as_str(),
                            "note" | "notes" | "definition" | "comment" | "备注" | "释义" | "笔记"
                        )
                    })
                    .unwrap_or(false);
                let col2_header = row
                    .get(2)
                    .map(|s| {
                        matches!(
                            s.trim().to_ascii_lowercase().as_str(),
                            "created_at" | "created" | "date" | "time"
                        )
                    })
                    .unwrap_or(false);
                if col1_header || col2_header {
                    continue;
                }
            }
            let note = row.get(1).map(|s| s.trim().to_string()).unwrap_or_default();
            let created_at = row.get(2).map(|s| s.trim().to_string()).unwrap_or_default();
            items.push(VocabItem {
                word: word.to_string(),
                note,
                created_at,
            });
        }
        return Ok(items);
    }

    // Plain TXT: one entry per line (`word` or `word\tnote`)
    let mut items = Vec::new();
    for line in trimmed.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (word, note) = if let Some((w, n)) = line.split_once('\t') {
            (w.trim(), n.trim())
        } else {
            (line, "")
        };
        if !word.is_empty() {
            items.push(VocabItem {
                word: word.to_string(),
                note: note.to_string(),
                created_at: String::new(),
            });
        }
    }
    Ok(items)
}

/// Only allow safe dictionary static asset extensions for loose files next to `.mdx`.
/// Prevents untrusted MDX entries from reading arbitrary user files (e.g. `.txt`/`.db`/`.json`)
/// when an `.mdx` was imported from a shared folder such as Downloads or Desktop.
pub fn is_allowed_loose_asset(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "css"
            | "js"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "svg"
            | "webp"
            | "ico"
            | "bmp"
            | "mp3"
            | "wav"
            | "ogg"
            | "m4a"
            | "aac"
            | "spx"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "eot"
    )
}

/// Strictly validate a relative asset path so Windows drive prefixes (`C:/...`),
/// UNC paths, root dirs, null bytes, and parent directory (`..`) segments are rejected.
pub fn safe_relative_subpath(raw: &str) -> Option<PathBuf> {
    let cleaned = raw.trim_start_matches(['/', '\\']).replace('\\', "/");
    if cleaned.is_empty() || cleaned.contains('\0') {
        return None;
    }
    // Reject Windows drive letter prefix like "C:/Windows/win.ini" or "c:foo" on all OSes
    if cleaned.len() >= 2
        && cleaned.as_bytes()[0].is_ascii_alphabetic()
        && cleaned.as_bytes()[1] == b':'
    {
        return None;
    }
    let mut out = PathBuf::new();
    for comp in Path::new(&cleaned).components() {
        match comp {
            Component::Normal(seg) => out.push(seg),
            _ => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

pub fn normalize_mdd_key(key: &str) -> String {
    let cleaned = key
        .trim()
        .replace('/', "\\")
        .trim_start_matches('\\')
        .to_lowercase();
    format!("\\{}", cleaned)
}

pub fn guess_mime_type(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if lower.ends_with(".js") {
        "application/javascript; charset=utf-8"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".mp3") {
        "audio/mpeg"
    } else if lower.ends_with(".wav") {
        "audio/wav"
    } else if lower.ends_with(".ogg") {
        "audio/ogg"
    } else if lower.ends_with(".woff2") {
        "font/woff2"
    } else if lower.ends_with(".woff") {
        "font/woff"
    } else if lower.ends_with(".ttf") {
        "font/ttf"
    } else {
        "application/octet-stream"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mdx::parser::build_synthetic_mdict_v2;

    #[test]
    fn test_db_import_lookup_redirect_and_mdd() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lexbuddy_db_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data"))?;
        fs::create_dir_all(dir.join("dicts"))?;

        let paths = AppPaths {
            exe_path: dir.join("LexBuddy.exe"),
            exe_dir: dir.clone(),
            data_dir: dir.join("data"),
            webview_dir: dir.join("data/webview2"),
            local_dicts_dir: dir.join("dicts"),
            db_path: dir.join("data/lexbuddy.db"),
            config_path: dir.join("data/config.json"),
            is_portable: true,
        };

        let mdx_path = dir.join("dicts/test.mdx");
        let mdd_path = dir.join("dicts/test.mdd");

        let mdx_bytes = build_synthetic_mdict_v2(
            "Test Dict",
            false,
            &[
                ("pragmatic", b"<link rel='stylesheet' href='style.css'/><b>Pragmatic</b>: practical.\0"),
                ("practical", b"@@@LINK=pragmatic\0"),
            ],
        )?;
        let mdd_bytes = build_synthetic_mdict_v2(
            "Test MDD",
            true,
            &[(r"\style.css", b"b { color: blue; }")],
        )?;
        fs::write(&mdx_path, mdx_bytes)?;
        fs::write(&mdd_path, mdd_bytes)?;

        let db = Database::open(paths)?;
        let info = db.import_mdx(&mdx_path)?;
        assert_eq!(info.name, "Test Dict");
        assert_eq!(info.entry_count, 2);
        assert_eq!(info.mdd_count, 1);

        let suggestions = db.suggest_words("pra", 10)?;
        assert_eq!(suggestions.len(), 2);

        let defs = db.lookup_word("practical")?;
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].word, "pragmatic");
        assert_eq!(defs[0].redirected_from.as_deref(), Some("practical"));
        assert!(defs[0].html.contains(&crate::mdx::parser::mdd_protocol_base(info.id)));

        let res = db.read_mdd_resource(info.id, "style.css")?.unwrap();
        assert_eq!(res.0, b"b { color: blue; }");
        assert!(res.1.starts_with("text/css"));

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn test_safe_relative_subpath() {
        assert_eq!(
            safe_relative_subpath("css/style.css"),
            Some(PathBuf::from("css").join("style.css"))
        );
        assert_eq!(
            safe_relative_subpath(r"\audio\us\hello.mp3"),
            Some(PathBuf::from("audio").join("us").join("hello.mp3"))
        );
        assert_eq!(safe_relative_subpath("C:/Windows/win.ini"), None);
        assert_eq!(safe_relative_subpath(r"c:\secret.txt"), None);
        assert_eq!(safe_relative_subpath("../secret.txt"), None);
        assert_eq!(safe_relative_subpath("assets/../../secret.txt"), None);
        assert_eq!(safe_relative_subpath("a\0b.png"), None);
        assert_eq!(safe_relative_subpath(""), None);

        assert!(is_allowed_loose_asset(Path::new("style.css")));
        assert!(is_allowed_loose_asset(Path::new("AUDIO/US.MP3")));
        assert!(!is_allowed_loose_asset(Path::new("passwords.txt")));
        assert!(!is_allowed_loose_asset(Path::new("config.json")));
        assert!(!is_allowed_loose_asset(Path::new("lexbuddy.db")));
        assert!(!is_allowed_loose_asset(Path::new("no_ext")));
    }

    #[test]
    fn test_broken_first_mdd_does_not_shift_second_mdd_index() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lexbuddy_mdd_idx_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data"))?;
        fs::create_dir_all(dir.join("dicts"))?;

        let paths = AppPaths {
            exe_path: dir.join("LexBuddy.exe"),
            exe_dir: dir.clone(),
            data_dir: dir.join("data"),
            webview_dir: dir.join("data/webview2"),
            local_dicts_dir: dir.join("dicts"),
            db_path: dir.join("data/lexbuddy.db"),
            config_path: dir.join("data/config.json"),
            is_portable: true,
        };

        let mdx_path = dir.join("dicts/broken_mdd.mdx");
        let mdd0_path = dir.join("dicts/broken_mdd.mdd");
        let mdd1_path = dir.join("dicts/broken_mdd.1.mdd");

        let mdx_bytes = build_synthetic_mdict_v2("Test", false, &[("hi", b"<b>hi</b>\0")])?;
        let mdd1_bytes = build_synthetic_mdict_v2("Part1", true, &[(r"\ok.css", b"b{color:red}")])?;
        fs::write(&mdx_path, mdx_bytes)?;
        fs::write(&mdd0_path, b"not a valid mdd")?;
        fs::write(&mdd1_path, mdd1_bytes)?;

        let db = Database::open(paths)?;
        let info = db.import_mdx(&mdx_path)?;
        assert_eq!(info.mdd_count, 1);

        let res = db.read_mdd_resource(info.id, "ok.css")?.unwrap();
        assert_eq!(res.0, b"b{color:red}");

        // Loose non-asset file next to .mdx must NOT be served, while loose .css IS served
        fs::write(dir.join("dicts/secret.txt"), b"top-secret")?;
        fs::write(dir.join("dicts/extra.css"), b"h1{color:green}")?;
        assert!(db.read_mdd_resource(info.id, "secret.txt")?.is_none());
        let loose_css = db.read_mdd_resource(info.id, "extra.css")?.unwrap();
        assert_eq!(loose_css.0, b"h1{color:green}");

        // lookup_word must NOT block even while write_conn is held by another operation
        let _write_guard = db.write_conn.lock().unwrap();
        let defs = db.lookup_word("hi")?;
        assert_eq!(defs.len(), 1);
        drop(_write_guard);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn test_duplicate_keys_merged_in_lookup() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lexbuddy_dup_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data"))?;
        fs::create_dir_all(dir.join("dicts"))?;

        let paths = AppPaths {
            exe_path: dir.join("LexBuddy.exe"),
            exe_dir: dir.clone(),
            data_dir: dir.join("data"),
            webview_dir: dir.join("data/webview2"),
            local_dicts_dir: dir.join("dicts"),
            db_path: dir.join("data/lexbuddy.db"),
            config_path: dir.join("data/config.json"),
            is_portable: true,
        };

        let mdx_path = dir.join("dicts/dup.mdx");
        let mdx_bytes = build_synthetic_mdict_v2(
            "Dup Dict",
            false,
            &[
                ("lead", b"<div>(verb) to guide</div>\0"),
                ("Lead", b"<div>(noun) a heavy metal</div>\0"),
                ("guide_alias", b"@@@LINK=lead\0"),
            ],
        )?;
        fs::write(&mdx_path, mdx_bytes)?;

        let db = Database::open(paths)?;
        db.import_mdx(&mdx_path)?;

        let defs = db.lookup_word("guide_alias")?;
        assert_eq!(defs.len(), 1);
        assert!(defs[0].html.contains("to guide"));
        assert!(defs[0].html.contains("a heavy metal"));
        assert!(defs[0].html.contains("lex-entry-sep"));
        assert_eq!(defs[0].redirected_from.as_deref(), Some("guide_alias"));

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn test_vocab_export_and_import_formats() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lexbuddy_vocab_io_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data"))?;

        let paths = AppPaths {
            exe_path: dir.join("LexBuddy.exe"),
            exe_dir: dir.clone(),
            data_dir: dir.join("data"),
            webview_dir: dir.join("data/webview2"),
            local_dicts_dir: dir.join("dicts"),
            db_path: dir.join("data/lexbuddy.db"),
            config_path: dir.join("data/config.json"),
            is_portable: true,
        };

        let db = Database::open(paths.clone())?;
        assert!(db.toggle_vocab("ephemeral", "short-lived, \"fleeting\"")?);
        assert!(db.toggle_vocab("pragmatic", "practical")?);

        let csv_path = dir.join("out.csv");
        let json_path = dir.join("out.json");
        let txt_path = dir.join("out.txt");

        assert_eq!(db.export_vocab_to_file(&csv_path)?, 2);
        assert_eq!(db.export_vocab_to_file(&json_path)?, 2);
        assert_eq!(db.export_vocab_to_file(&txt_path)?, 2);

        // Import into a fresh database and verify deduplication + notes
        let dir2 = std::env::temp_dir().join(format!("lexbuddy_vocab_io2_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir2);
        fs::create_dir_all(dir2.join("data"))?;
        let db2 = Database::open(AppPaths {
            exe_path: dir2.join("LexBuddy.exe"),
            exe_dir: dir2.clone(),
            data_dir: dir2.join("data"),
            webview_dir: dir2.join("data/webview2"),
            local_dicts_dir: dir2.join("dicts"),
            db_path: dir2.join("data/lexbuddy.db"),
            config_path: dir2.join("data/config.json"),
            is_portable: true,
        })?;

        let res_csv = db2.import_vocab_from_file(&csv_path)?;
        assert_eq!(res_csv.added, 2);
        assert_eq!(res_csv.skipped, 0);
        assert_eq!(res_csv.total, 2);

        let list = db2.list_vocab()?;
        let eph = list.iter().find(|v| v.word == "ephemeral").unwrap();
        assert_eq!(eph.note, "short-lived, \"fleeting\"");

        // Re-importing JSON + extra TXT words should skip duplicates case-insensitively
        let res_json = db2.import_vocab_from_file(&json_path)?;
        assert_eq!(res_json.added, 0);
        assert_eq!(res_json.skipped, 2);

        let extra_txt = dir2.join("extra.txt");
        fs::write(&extra_txt, "# comment\nPRAGMATIC\nubiquitous\tfound everywhere\n")?;
        let res_txt = db2.import_vocab_from_file(&extra_txt)?;
        assert_eq!(res_txt.added, 1);
        assert_eq!(res_txt.skipped, 1);
        assert_eq!(res_txt.total, 3);

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&dir2);
        Ok(())
    }

    #[test]
    fn test_lookup_respects_sort_order_and_skips_misses() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lexbuddy_order_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data"))?;
        fs::create_dir_all(dir.join("dicts"))?;

        let paths = AppPaths {
            exe_path: dir.join("LexBuddy.exe"),
            exe_dir: dir.clone(),
            data_dir: dir.join("data"),
            webview_dir: dir.join("data/webview2"),
            local_dicts_dir: dir.join("dicts"),
            db_path: dir.join("data/lexbuddy.db"),
            config_path: dir.join("data/config.json"),
            is_portable: true,
        };

        let make_dict = |filename: &str, title: &str, entries: &[(&str, &[u8])]| -> Result<PathBuf> {
            let p = dir.join("dicts").join(filename);
            let bytes = build_synthetic_mdict_v2(title, false, entries)?;
            fs::write(&p, bytes)?;
            Ok(p)
        };

        let p1 = make_dict("d1.mdx", "Dict1", &[("other", b"<b>other</b>\0")])?;
        let p2 = make_dict("d2.mdx", "Dict2", &[("target", b"<b>from2</b>\0")])?;
        let p3 = make_dict("d3.mdx", "Dict3", &[("unrelated", b"<b>x</b>\0")])?;
        let p4 = make_dict("d4.mdx", "Dict4", &[("target", b"<b>from4</b>\0")])?;

        let db = Database::open(paths)?;
        let i1 = db.import_mdx(&p1)?;
        let i2 = db.import_mdx(&p2)?;
        let i3 = db.import_mdx(&p3)?;
        let i4 = db.import_mdx(&p4)?;

        // Order: [Dict1(miss), Dict2(hit), Dict3(miss), Dict4(hit)] -> returns [Dict2, Dict4]
        let defs = db.lookup_word("target")?;
        assert_eq!(
            defs.iter().map(|d| d.dict_name.as_str()).collect::<Vec<_>>(),
            vec!["Dict2", "Dict4"]
        );

        // Reorder to [Dict4, Dict3, Dict2, Dict1] -> returns [Dict4, Dict2]
        db.reorder_dictionaries(&[i4.id, i3.id, i2.id, i1.id])?;
        let defs_reordered = db.lookup_word("target")?;
        assert_eq!(
            defs_reordered
                .iter()
                .map(|d| d.dict_name.as_str())
                .collect::<Vec<_>>(),
            vec!["Dict4", "Dict2"]
        );

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn test_suggest_words_prefers_single_words_on_short_prefix() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lexbuddy_suggest_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data"))?;
        fs::create_dir_all(dir.join("dicts"))?;
        let paths = AppPaths {
            exe_path: dir.join("LexBuddy.exe"),
            exe_dir: dir.clone(),
            data_dir: dir.join("data"),
            webview_dir: dir.join("data/webview2"),
            local_dicts_dir: dir.join("dicts"),
            db_path: dir.join("data/lexbuddy.db"),
            config_path: dir.join("data/config.json"),
            is_portable: true,
        };
        let mdx_path = dir.join("dicts/suggest.mdx");
        let mut entries: Vec<(String, &[u8])> = (0..120)
            .map(|i| (format!("go phrase {}", i), b"phrase\0" as &[u8]))
            .collect();
        entries.push(("good".to_string(), b"adj\0"));
        entries.push(("gold".to_string(), b"n\0"));
        let entry_refs: Vec<(&str, &[u8])> =
            entries.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        fs::write(&mdx_path, build_synthetic_mdict_v2("Sug", false, &entry_refs)?)?;

        let db = Database::open(paths)?;
        db.import_mdx(&mdx_path)?;
        let words: Vec<String> = db
            .suggest_words("go", 10)?
            .into_iter()
            .map(|s| s.word)
            .collect();
        assert!(words.contains(&"good".to_string()), "missing good in {:?}", words);
        assert!(words.contains(&"gold".to_string()), "missing gold in {:?}", words);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn test_reimport_preserves_order_enabled_and_clears_cache() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lexbuddy_reimport_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data"))?;
        fs::create_dir_all(dir.join("dicts"))?;
        let paths = AppPaths {
            exe_path: dir.join("LexBuddy.exe"),
            exe_dir: dir.clone(),
            data_dir: dir.join("data"),
            webview_dir: dir.join("data/webview2"),
            local_dicts_dir: dir.join("dicts"),
            db_path: dir.join("data/lexbuddy.db"),
            config_path: dir.join("data/config.json"),
            is_portable: true,
        };
        let p1 = dir.join("dicts/one.mdx");
        let p2 = dir.join("dicts/two.mdx");
        fs::write(&p1, build_synthetic_mdict_v2("One", false, &[("alpha", b"v1 alpha\0")])?)?;
        fs::write(&p2, build_synthetic_mdict_v2("Two", false, &[("beta", b"v1 beta\0")])?)?;

        let db = Database::open(paths)?;
        let i1 = db.import_mdx(&p1)?;
        let _i2 = db.import_mdx(&p2)?;
        db.set_dictionary_enabled(i1.id, false)?;

        // Populate block cache via a lookup before replacing the file in place.
        db.set_dictionary_enabled(i1.id, true)?;
        let before = db.lookup_word("alpha")?;
        assert!(before[0].html.contains("v1 alpha"));
        db.set_dictionary_enabled(i1.id, false)?;

        fs::write(&p1, build_synthetic_mdict_v2("One Updated", false, &[("alpha", b"v2 alpha\0")])?)?;
        let re = db.import_mdx(&p1)?;
        assert_eq!(re.id, i1.id);
        assert_eq!(re.sort_order, i1.sort_order);
        assert!(!re.enabled, "re-import must keep disabled state");

        db.set_dictionary_enabled(i1.id, true)?;
        let after = db.lookup_word("alpha")?;
        assert!(
            after[0].html.contains("v2 alpha"),
            "block cache returned stale content: {}",
            after[0].html
        );

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn test_vocab_csv_guards_and_size_limit() -> Result<()> {
        assert_eq!(csv_escape_field("=HYPERLINK(\"x\")"), "\"'=HYPERLINK(\"\"x\"\")\"");
        assert_eq!(csv_escape_field("+cmd"), "'+cmd");
        assert_eq!(csv_escape_field("normal"), "normal");

        // First row is a real word named "word" with a note -> must NOT be skipped as header.
        let items = parse_vocab_import_text("word,hello world\n", "csv")?;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].word, "word");
        assert_eq!(items[0].note, "hello world");

        // Actual LexBuddy header -> skipped.
        let items_h = parse_vocab_import_text("word,note,created_at\nhello,hi,2026\n", "csv")?;
        assert_eq!(items_h.len(), 1);
        assert_eq!(items_h[0].word, "hello");

        let dir = std::env::temp_dir().join(format!("lexbuddy_csv_size_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data"))?;
        fs::write(dir.join("big.txt"), vec![b'a'; 17 * 1024 * 1024])?;
        let db = Database::open(AppPaths {
            exe_path: dir.join("LexBuddy.exe"),
            exe_dir: dir.clone(),
            data_dir: dir.join("data"),
            webview_dir: dir.join("data/webview2"),
            local_dicts_dir: dir.join("dicts"),
            db_path: dir.join("data/lexbuddy.db"),
            config_path: dir.join("data/config.json"),
            is_portable: true,
        })?;
        assert!(db.import_vocab_from_file(&dir.join("big.txt")).is_err());
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn test_online_dict_cache_crud() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("lexbuddy_online_cache_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data"))?;
        let db = Database::open(AppPaths {
            exe_path: dir.join("LexBuddy.exe"),
            exe_dir: dir.clone(),
            data_dir: dir.join("data"),
            webview_dir: dir.join("data/webview2"),
            local_dicts_dir: dir.join("dicts"),
            db_path: dir.join("data/lexbuddy.db"),
            config_path: dir.join("data/config.json"),
            is_portable: true,
        })?;
        assert!(db.get_online_dict_cache("free_dict", "hello").is_none());
        db.put_online_dict_cache("free_dict", "hello", r#"[{"headword":"hello"}]"#)?;
        assert_eq!(
            db.get_online_dict_cache("free_dict", "hello").as_deref(),
            Some(r#"[{"headword":"hello"}]"#)
        );
        db.put_online_dict_cache("free_dict", "hello", r#"[{"headword":"hello2"}]"#)?;
        assert_eq!(
            db.get_online_dict_cache("free_dict", "hello").as_deref(),
            Some(r#"[{"headword":"hello2"}]"#)
        );
        db.clear_online_dict_cache()?;
        assert!(db.get_online_dict_cache("free_dict", "hello").is_none());
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
