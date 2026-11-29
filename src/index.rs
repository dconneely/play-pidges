use std::collections::{HashMap, HashSet};
use std::path::Path;

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Transaction};

use crate::error::PidgesError;
use crate::memory::Status;

const SCHEMA_VERSION: i64 = 4;

pub struct Index {
    connection: Connection,
}

#[derive(Debug, Clone)]
pub struct IndexEntry {
    pub collection: String,
    pub key: String,
    pub subject: String,
    pub kind: String,
    pub status: String,
    pub tags: Vec<String>,
    pub sources: Vec<String>,
    pub updated_by: String,
    pub updated_at: String,
    pub revision: String,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct FileState {
    pub path: String,
    pub len: i64,
    pub mtime_nanos: i64,
}

#[derive(Debug, Clone)]
pub struct IndexErrorRow {
    pub path: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct IndexedMemory {
    pub collection: String,
    pub key: String,
    pub subject: String,
    pub kind: String,
    pub status: String,
    pub tags: Vec<String>,
    pub sources: Vec<String>,
    pub updated_by: String,
    pub updated_at: String,
    pub revision: String,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct RememberFilters {
    pub collection: Option<String>,
    pub include_global: bool,
    pub kinds: Vec<String>,
    pub tags: Vec<String>,
    pub status: Status,
}

impl Index {
    pub fn open(path: &Path) -> Result<Self, PidgesError> {
        let connection = Connection::open(path)
            .map_err(|error| PidgesError::index(format!("cannot open search index: {error}")))?;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(|error| PidgesError::index(format!("cannot enable WAL: {error}")))?;
        // WAL NORMAL keeps the disposable index crash-safe enough without the
        // cost of a full fsync on every rebuild or mutation.
        connection
            .pragma_update(None, "synchronous", "NORMAL")
            .map_err(|error| PidgesError::index(format!("cannot set synchronous mode: {error}")))?;
        connection
            .busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|error| PidgesError::index(format!("cannot set busy timeout: {error}")))?;
        connection
            .pragma_update(None, "cache_size", -16_000)
            .map_err(|error| PidgesError::index(format!("cannot set cache size: {error}")))?;
        connection
            .pragma_update(None, "temp_store", "MEMORY")
            .map_err(|error| PidgesError::index(format!("cannot set temp store: {error}")))?;
        connection
            .pragma_update(None, "mmap_size", 67_108_864)
            .map_err(|error| PidgesError::index(format!("cannot set mmap size: {error}")))?;
        let mut index = Self { connection };
        index.ensure_schema()?;
        Ok(index)
    }

    fn ensure_schema(&mut self) -> Result<(), PidgesError> {
        let version: i64 = self
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|error| PidgesError::index(error.to_string()))?;
        if version == SCHEMA_VERSION {
            return Ok(());
        }
        self.connection
            .execute_batch(
                "DROP TABLE IF EXISTS memories;
                 DROP TABLE IF EXISTS memory_tags;
                 DROP TABLE IF EXISTS fts_exact;
                 DROP TABLE IF EXISTS fts_porter;
                 DROP TABLE IF EXISTS file_state;
                 DROP TABLE IF EXISTS index_errors;
                 PRAGMA user_version = 0;",
            )
            .map_err(|error| PidgesError::index(error.to_string()))?;
        self.connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS memories (
                    rowid INTEGER PRIMARY KEY,
                    collection TEXT NOT NULL,
                    key TEXT NOT NULL,
                    subject TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    status TEXT NOT NULL,
                    tags TEXT NOT NULL,
                    sources TEXT NOT NULL,
                    updated_by TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    revision TEXT NOT NULL,
                    body TEXT NOT NULL,
                    UNIQUE(collection, key)
                );
                CREATE TABLE IF NOT EXISTS memory_tags (
                    memory_rowid INTEGER NOT NULL,
                    tag TEXT NOT NULL,
                    PRIMARY KEY (memory_rowid, tag)
                ) WITHOUT ROWID;
                CREATE INDEX IF NOT EXISTS memory_tags_by_tag
                    ON memory_tags(tag, memory_rowid);
                CREATE INDEX IF NOT EXISTS memories_recall
                    ON memories(status, collection, updated_at DESC);
                CREATE VIRTUAL TABLE IF NOT EXISTS fts_exact USING fts5(
                    subject,
                    tags,
                    body,
                    tokenize = 'unicode61 remove_diacritics 2'
                );
                CREATE VIRTUAL TABLE IF NOT EXISTS fts_porter USING fts5(
                    subject,
                    tags,
                    body,
                    tokenize = 'porter unicode61 remove_diacritics 2'
                );
                CREATE TABLE IF NOT EXISTS file_state (
                    path TEXT PRIMARY KEY,
                    len INTEGER NOT NULL,
                    mtime_nanos INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS index_errors (
                    path TEXT PRIMARY KEY,
                    code TEXT NOT NULL,
                    message TEXT NOT NULL
                );",
            )
            .map_err(|error| PidgesError::index(error.to_string()))?;
        self.connection
            .pragma_update(None, "user_version", SCHEMA_VERSION)
            .map_err(|error| PidgesError::index(error.to_string()))?;
        Ok(())
    }

    pub fn rebuild(
        &mut self,
        entries: &[IndexEntry],
        states: &[FileState],
        errors: &[IndexErrorRow],
    ) -> Result<(), PidgesError> {
        let transaction = self
            .connection
            .transaction()
            .map_err(|error| PidgesError::index(error.to_string()))?;
        transaction
            .execute_batch(
                "DELETE FROM memories; DELETE FROM memory_tags; DELETE FROM fts_exact;
                 DELETE FROM fts_porter; DELETE FROM file_state; DELETE FROM index_errors;",
            )
            .map_err(|error| PidgesError::index(error.to_string()))?;
        for entry in entries {
            insert_entry(&transaction, entry)?;
        }
        let mut state_statement = transaction
            .prepare_cached(
                "INSERT OR REPLACE INTO file_state(path, len, mtime_nanos) VALUES (?1, ?2, ?3)",
            )
            .map_err(|error| PidgesError::index(error.to_string()))?;
        for state in states {
            state_statement
                .execute(params![state.path, state.len, state.mtime_nanos])
                .map_err(|error| PidgesError::index(error.to_string()))?;
        }
        drop(state_statement);
        let mut error_statement = transaction
            .prepare_cached(
                "INSERT OR REPLACE INTO index_errors(path, code, message) VALUES (?1, ?2, ?3)",
            )
            .map_err(|error| PidgesError::index(error.to_string()))?;
        for error in errors {
            error_statement
                .execute(params![error.path, error.code, error.message])
                .map_err(|error| PidgesError::index(error.to_string()))?;
        }
        drop(error_statement);
        transaction
            .commit()
            .map_err(|error| PidgesError::index(error.to_string()))?;
        Ok(())
    }

    pub fn upsert(&mut self, entry: &IndexEntry, state: &FileState) -> Result<(), PidgesError> {
        let transaction = self
            .connection
            .transaction()
            .map_err(|error| PidgesError::index(error.to_string()))?;
        let existing: Option<i64> = transaction
            .query_row(
                "SELECT rowid FROM memories WHERE collection = ?1 AND key = ?2",
                params![entry.collection, entry.key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| PidgesError::index(error.to_string()))?;
        if let Some(rowid) = existing {
            delete_fts(&transaction, rowid)?;
            delete_tags(&transaction, rowid)?;
            transaction
                .execute(
                    "UPDATE memories SET subject = ?1, kind = ?2, status = ?3, tags = ?4,
                     sources = ?5, updated_by = ?6, updated_at = ?7, revision = ?8, body = ?9
                     WHERE rowid = ?10",
                    params![
                        entry.subject,
                        entry.kind,
                        entry.status,
                        tags_text(&entry.tags),
                        sources_json(&entry.sources),
                        entry.updated_by,
                        entry.updated_at,
                        entry.revision,
                        entry.body,
                        rowid
                    ],
                )
                .map_err(|error| PidgesError::index(error.to_string()))?;
            insert_fts(&transaction, rowid, entry)?;
            insert_tags(&transaction, rowid, &entry.tags)?;
        } else {
            transaction
                .execute(
                    "INSERT INTO memories(collection, key, subject, kind, status, tags, sources,
                     updated_by, updated_at, revision, body)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        entry.collection,
                        entry.key,
                        entry.subject,
                        entry.kind,
                        entry.status,
                        tags_text(&entry.tags),
                        sources_json(&entry.sources),
                        entry.updated_by,
                        entry.updated_at,
                        entry.revision,
                        entry.body
                    ],
                )
                .map_err(|error| PidgesError::index(error.to_string()))?;
            let rowid = transaction.last_insert_rowid();
            insert_fts(&transaction, rowid, entry)?;
            insert_tags(&transaction, rowid, &entry.tags)?;
        }
        transaction
            .execute(
                "INSERT OR REPLACE INTO file_state(path, len, mtime_nanos) VALUES (?1, ?2, ?3)",
                params![state.path, state.len, state.mtime_nanos],
            )
            .map_err(|error| PidgesError::index(error.to_string()))?;
        transaction
            .execute(
                "DELETE FROM index_errors WHERE path = ?1",
                params![state.path],
            )
            .map_err(|error| PidgesError::index(error.to_string()))?;
        transaction
            .commit()
            .map_err(|error| PidgesError::index(error.to_string()))?;
        Ok(())
    }

    pub fn delete(&mut self, collection: &str, key: &str) -> Result<(), PidgesError> {
        let transaction = self
            .connection
            .transaction()
            .map_err(|error| PidgesError::index(error.to_string()))?;
        let rowid: Option<i64> = transaction
            .query_row(
                "SELECT rowid FROM memories WHERE collection = ?1 AND key = ?2",
                params![collection, key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| PidgesError::index(error.to_string()))?;
        if let Some(rowid) = rowid {
            delete_fts(&transaction, rowid)?;
            delete_tags(&transaction, rowid)?;
        }
        transaction
            .execute(
                "DELETE FROM memories WHERE collection = ?1 AND key = ?2",
                params![collection, key],
            )
            .map_err(|error| PidgesError::index(error.to_string()))?;
        transaction
            .commit()
            .map_err(|error| PidgesError::index(error.to_string()))?;
        Ok(())
    }

    pub fn delete_path(&mut self, path: &str) -> Result<(), PidgesError> {
        self.connection
            .execute("DELETE FROM file_state WHERE path = ?1", params![path])
            .map_err(|error| PidgesError::index(error.to_string()))?;
        Ok(())
    }

    pub fn is_empty(&self) -> Result<bool, PidgesError> {
        let count: i64 = self
            .connection
            .query_row("SELECT COUNT(*) FROM file_state", [], |row| row.get(0))
            .map_err(|error| PidgesError::index(error.to_string()))?;
        Ok(count == 0)
    }

    pub fn quick_check(&self) -> Result<bool, PidgesError> {
        let mut statement = self
            .connection
            .prepare("PRAGMA quick_check")
            .map_err(|error| PidgesError::index(error.to_string()))?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|error| PidgesError::index(error.to_string()))?;
        for row in rows {
            let result = row.map_err(|error| PidgesError::index(error.to_string()))?;
            if result != "ok" {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn file_states(&self) -> Result<HashMap<String, (i64, i64)>, PidgesError> {
        let mut statement = self
            .connection
            .prepare("SELECT path, len, mtime_nanos FROM file_state")
            .map_err(|error| PidgesError::index(error.to_string()))?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))
            .map_err(|error| PidgesError::index(error.to_string()))?;
        let mut states = HashMap::new();
        for row in rows {
            let (path, state) = row.map_err(|error| PidgesError::index(error.to_string()))?;
            states.insert(path, state);
        }
        Ok(states)
    }

    pub fn corrupt_count(&self) -> Result<usize, PidgesError> {
        let count: i64 = self
            .connection
            .query_row("SELECT COUNT(*) FROM index_errors", [], |row| row.get(0))
            .map_err(|error| PidgesError::index(error.to_string()))?;
        Ok(count as usize)
    }

    pub fn errors(&self) -> Result<Vec<IndexErrorRow>, PidgesError> {
        let mut statement = self
            .connection
            .prepare("SELECT path, code, message FROM index_errors ORDER BY path")
            .map_err(|error| PidgesError::index(error.to_string()))?;
        let rows = statement
            .query_map([], |row| {
                Ok(IndexErrorRow {
                    path: row.get(0)?,
                    code: row.get(1)?,
                    message: row.get(2)?,
                })
            })
            .map_err(|error| PidgesError::index(error.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| PidgesError::index(error.to_string()))
    }

    pub fn recall(
        &self,
        query: Option<&str>,
        filters: &RememberFilters,
        limit: usize,
        exclude: Option<(&str, &str)>,
    ) -> Result<(Vec<IndexedMemory>, usize), PidgesError> {
        let tokens = query.map(query_tokens).unwrap_or_default();
        let mut filter_sql = Vec::new();
        let mut filter_params = Vec::new();
        filter_sql.push("m.status = ?".to_string());
        filter_params.push(SqlValue::Text(filters.status.as_str().to_string()));
        if let Some(collection) = &filters.collection {
            filter_sql
                .push("(m.collection = ? OR (? = 1 AND m.collection = 'global'))".to_string());
            filter_params.push(SqlValue::Text(collection.clone()));
            filter_params.push(SqlValue::Integer(i64::from(filters.include_global)));
        }
        if !filters.kinds.is_empty() {
            let placeholders = vec!["?"; filters.kinds.len()].join(", ");
            filter_sql.push(format!("m.kind IN ({placeholders})"));
            for kind in &filters.kinds {
                filter_params.push(SqlValue::Text(kind.clone()));
            }
        }
        for tag in &filters.tags {
            filter_sql.push(
                "EXISTS (SELECT 1 FROM memory_tags mt
                 WHERE mt.memory_rowid = m.rowid
                   AND (mt.tag = ? OR (mt.tag >= ? AND mt.tag < ?)))"
                    .to_string(),
            );
            filter_params.push(SqlValue::Text(tag.clone()));
            filter_params.push(SqlValue::Text(format!("{tag}/")));
            filter_params.push(SqlValue::Text(format!("{tag}0")));
        }
        if let Some((collection, key)) = exclude {
            filter_sql.push("NOT (m.collection = ? AND m.key = ?)".to_string());
            filter_params.push(SqlValue::Text(collection.to_string()));
            filter_params.push(SqlValue::Text(key.to_string()));
        }
        let filter_sql = filter_sql.join(" AND ");

        if tokens.is_empty() {
            let sql = format!(
                "SELECT m.collection, m.key, m.subject, m.kind, m.status, m.tags, m.sources,
                 m.updated_by, m.updated_at, m.revision, m.body, COUNT(*) OVER () AS total
                 FROM memories m WHERE {filter_sql}
                 ORDER BY m.updated_at DESC LIMIT ?"
            );
            let mut values = filter_params;
            values.push(SqlValue::Integer(limit as i64));
            self.query_memories(&sql, values)
        } else {
            let and_query = tokens
                .iter()
                .map(|token| format!("\"{token}\""))
                .collect::<Vec<_>>()
                .join(" AND ");
            let (mut and_memories, and_total) =
                self.recall_ranked(&and_query, &filter_sql, &filter_params, limit)?;
            if and_memories.len() >= limit {
                return Ok((and_memories, and_total));
            }
            let or_query = tokens
                .iter()
                .map(|token| format!("\"{token}\""))
                .collect::<Vec<_>>()
                .join(" OR ");
            let (or_memories, or_total) =
                self.recall_ranked(&or_query, &filter_sql, &filter_params, limit)?;
            let mut seen = and_memories
                .iter()
                .map(|memory| (memory.collection.clone(), memory.key.clone()))
                .collect::<HashSet<_>>();
            for memory in or_memories {
                if and_memories.len() >= limit {
                    break;
                }
                if seen.insert((memory.collection.clone(), memory.key.clone())) {
                    and_memories.push(memory);
                }
            }
            Ok((and_memories, or_total.max(and_total)))
        }
    }

    fn recall_ranked(
        &self,
        match_query: &str,
        filter_sql: &str,
        filter_params: &[SqlValue],
        limit: usize,
    ) -> Result<(Vec<IndexedMemory>, usize), PidgesError> {
        let ctes = "WITH hits AS MATERIALIZED (
                SELECT rowid, bm25(fts_exact, 10.0, 5.0, 1.0) AS score
                FROM fts_exact WHERE fts_exact MATCH ?
                UNION ALL
                SELECT rowid, bm25(fts_porter, 10.0, 5.0, 1.0) AS score
                FROM fts_porter WHERE fts_porter MATCH ?
            ), ranked AS MATERIALIZED (
                SELECT rowid, SUM(score) AS score FROM hits GROUP BY rowid
            )";
        let from = format!(
            "FROM ranked r
            JOIN memories m ON m.rowid = r.rowid
            WHERE {filter_sql}"
        );
        let sql = format!(
            "{ctes}
             SELECT m.collection, m.key, m.subject, m.kind, m.status, m.tags, m.sources,
             m.updated_by, m.updated_at, m.revision, m.body, COUNT(*) OVER () AS total
             {from}
             ORDER BY r.score ASC, m.updated_at DESC
             LIMIT ?"
        );
        let mut values = vec![
            SqlValue::Text(match_query.to_string()),
            SqlValue::Text(match_query.to_string()),
        ];
        values.extend(filter_params.iter().cloned());
        values.push(SqlValue::Integer(limit as i64));
        self.query_memories(&sql, values)
    }

    fn query_memories(
        &self,
        sql: &str,
        values: Vec<SqlValue>,
    ) -> Result<(Vec<IndexedMemory>, usize), PidgesError> {
        let mut statement = self
            .connection
            .prepare_cached(sql)
            .map_err(|error| PidgesError::index(error.to_string()))?;
        let rows = statement
            .query_map(params_from_iter(values.iter()), |row| {
                let tags: String = row.get(5)?;
                let sources: String = row.get(6)?;
                Ok((
                    IndexedMemory {
                        collection: row.get(0)?,
                        key: row.get(1)?,
                        subject: row.get(2)?,
                        kind: row.get(3)?,
                        status: row.get(4)?,
                        tags: split_tags(&tags),
                        sources: serde_json::from_str(&sources).unwrap_or_default(),
                        updated_by: row.get(7)?,
                        updated_at: row.get(8)?,
                        revision: row.get(9)?,
                        body: row.get(10)?,
                    },
                    row.get::<_, i64>(11)?,
                ))
            })
            .map_err(|error| PidgesError::index(error.to_string()))?;
        let rows = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| PidgesError::index(error.to_string()))?;
        let total = rows.first().map_or(0, |(_, total)| *total).max(0) as usize;
        Ok((rows.into_iter().map(|(memory, _)| memory).collect(), total))
    }
}

fn insert_entry(transaction: &Transaction<'_>, entry: &IndexEntry) -> Result<(), PidgesError> {
    transaction
        .prepare_cached(
            "INSERT INTO memories(collection, key, subject, kind, status, tags, sources,
             updated_by, updated_at, revision, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )
        .map_err(|error| PidgesError::index(error.to_string()))?
        .execute(params![
            entry.collection,
            entry.key,
            entry.subject,
            entry.kind,
            entry.status,
            tags_text(&entry.tags),
            sources_json(&entry.sources),
            entry.updated_by,
            entry.updated_at,
            entry.revision,
            entry.body
        ])
        .map_err(|error| PidgesError::index(error.to_string()))?;
    let rowid = transaction.last_insert_rowid();
    insert_fts(transaction, rowid, entry)?;
    insert_tags(transaction, rowid, &entry.tags)
}

fn insert_tags(
    transaction: &Transaction<'_>,
    rowid: i64,
    tags: &[String],
) -> Result<(), PidgesError> {
    let mut statement = transaction
        .prepare_cached("INSERT OR IGNORE INTO memory_tags(memory_rowid, tag) VALUES (?1, ?2)")
        .map_err(|error| PidgesError::index(error.to_string()))?;
    for tag in tags {
        statement
            .execute(params![rowid, tag])
            .map_err(|error| PidgesError::index(error.to_string()))?;
    }
    Ok(())
}

fn delete_tags(transaction: &Transaction<'_>, rowid: i64) -> Result<(), PidgesError> {
    transaction
        .execute(
            "DELETE FROM memory_tags WHERE memory_rowid = ?1",
            params![rowid],
        )
        .map_err(|error| PidgesError::index(error.to_string()))?;
    Ok(())
}

fn insert_fts(
    transaction: &Transaction<'_>,
    rowid: i64,
    entry: &IndexEntry,
) -> Result<(), PidgesError> {
    let tags = tags_text(&entry.tags);
    transaction
        .prepare_cached("INSERT INTO fts_exact(rowid, subject, tags, body) VALUES (?1, ?2, ?3, ?4)")
        .map_err(|error| PidgesError::index(error.to_string()))?
        .execute(params![rowid, entry.subject, &tags, entry.body])
        .map_err(|error| PidgesError::index(error.to_string()))?;
    transaction
        .prepare_cached(
            "INSERT INTO fts_porter(rowid, subject, tags, body) VALUES (?1, ?2, ?3, ?4)",
        )
        .map_err(|error| PidgesError::index(error.to_string()))?
        .execute(params![rowid, entry.subject, &tags, entry.body])
        .map_err(|error| PidgesError::index(error.to_string()))?;
    Ok(())
}

fn delete_fts(transaction: &Transaction<'_>, rowid: i64) -> Result<(), PidgesError> {
    transaction
        .execute("DELETE FROM fts_exact WHERE rowid = ?1", params![rowid])
        .map_err(|error| PidgesError::index(error.to_string()))?;
    transaction
        .execute("DELETE FROM fts_porter WHERE rowid = ?1", params![rowid])
        .map_err(|error| PidgesError::index(error.to_string()))?;
    Ok(())
}

fn tags_text(tags: &[String]) -> String {
    if tags.is_empty() {
        String::new()
    } else {
        format!(" {} ", tags.join(" "))
    }
}

fn split_tags(tags: &str) -> Vec<String> {
    tags.split_whitespace().map(str::to_string).collect()
}

fn sources_json(sources: &[String]) -> String {
    serde_json::to_string(sources).unwrap_or_else(|_| "[]".to_string())
}

fn query_tokens(query: &str) -> Vec<String> {
    const STOPWORDS: [&str; 30] = [
        "the", "a", "an", "and", "or", "of", "to", "in", "on", "for", "with", "by", "as", "at",
        "from", "is", "are", "be", "not", "no", "do", "does", "this", "that", "it", "its", "into",
        "over", "when", "where",
    ];
    let mut seen = HashSet::new();
    let mut tokens = Vec::new();
    for token in query.split(|character: char| !(character.is_alphanumeric() || character == '_')) {
        if !token.chars().any(char::is_alphanumeric) {
            continue;
        }
        let token = token.to_lowercase();
        if seen.insert(token.clone()) {
            tokens.push(token);
        }
        if tokens.len() == 16 {
            break;
        }
    }
    let filtered = tokens
        .iter()
        .filter(|token| !STOPWORDS.contains(&token.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    if filtered.is_empty() {
        tokens
    } else {
        filtered
    }
}
