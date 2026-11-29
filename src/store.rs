use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::Utc;
use serde::Serialize;
use serde_json::Value;
use sha2::Digest;

use crate::error::{ErrorCode, PidgesError};
use crate::fsutil::is_link_like;
use crate::git::GitVault;
use crate::index::{FileState, Index, IndexEntry, IndexErrorRow, IndexedMemory, RememberFilters};
use crate::limits;
use crate::memory::{self, Kind, MemoryContent, MemoryRecord, MemorySummary, RecallItem, Status};
use crate::names;
use crate::time;

pub struct Store {
    root: PathBuf,
    vault: PathBuf,
    vault_mutex: Mutex<()>,
    git: GitVault,
    index: Mutex<Index>,
    scan_cache: Mutex<Option<(std::time::Instant, BTreeMap<String, FileState>)>>,
    clean_cache: Mutex<Option<std::time::Instant>>,
}

const SCAN_CACHE_TTL: Duration = Duration::from_secs(1);

struct VaultLock<'a> {
    // Fields drop in declaration order: release the OS lock before the mutex.
    _file: File,
    _guard: MutexGuard<'a, ()>,
}

#[derive(Debug, Clone)]
pub struct RememberRequest {
    pub collection: String,
    pub key: String,
    pub subject: String,
    pub kind: Kind,
    pub body: Option<String>,
    pub tags: Vec<String>,
    pub sources: Vec<String>,
    pub data: Option<Value>,
    pub updated_by: String,
    pub expected_revision: Option<Option<String>>,
    pub supersedes: Option<String>,
    pub supersedes_expected_revision: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SimilarEntry {
    #[serde(rename = "ref")]
    pub reference: String,
    pub subject: String,
    pub updated_at: String,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RememberResult {
    #[serde(rename = "ref")]
    pub reference: String,
    pub revision: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub similar_entries: Vec<SimilarEntry>,
    pub index_stale: bool,
}

#[derive(Debug, Clone)]
pub struct RecallRequest {
    pub query: Option<String>,
    pub collection: Option<String>,
    pub include_global: bool,
    pub kinds: Vec<Kind>,
    pub tags: Vec<String>,
    pub status: Status,
    pub max_chars: Option<u64>,
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecallResult {
    pub memories: Vec<RecallItem>,
    pub total_matches: usize,
    pub corrupt_count: usize,
    pub index_stale: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForgetMode {
    Deprecate,
    Delete,
}

#[derive(Debug, Clone)]
pub struct ForgetRequest {
    pub collection: String,
    pub key: String,
    pub mode: ForgetMode,
    pub reason: Option<String>,
    pub updated_by: String,
    pub expected_revision: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ForgetResult {
    pub changed: bool,
    pub status: String,
    pub revision: Option<String>,
    pub index_stale: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ListError {
    pub key: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ListResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collections: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entries: Option<Vec<MemorySummary>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<ListError>,
    pub next_cursor: Option<String>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, PidgesError> {
        fs::create_dir_all(path)
            .map_err(|error| PidgesError::io("cannot create the storage root", error))?;
        let root = dunce::canonicalize(path)
            .map_err(|error| PidgesError::io("cannot resolve the storage root", error))?;
        reject_v1_layout(&root)?;

        let vault = root.join("vault");
        ensure_real_directory(&vault)?;
        let vault_mutex = Mutex::new(());
        let git;
        let index;
        {
            let _lock = lock_vault(&root, &vault_mutex)?;
            git = GitVault::open(&root)?;
            index = open_index(&root)?;
        }
        let store = Self {
            root,
            vault,
            vault_mutex,
            git,
            index: Mutex::new(index),
            scan_cache: Mutex::new(None),
            clean_cache: Mutex::new(None),
        };
        store.sync_index_if_needed()?;
        Ok(store)
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn lock(&self) -> Result<VaultLock<'_>, PidgesError> {
        lock_vault(&self.root, &self.vault_mutex)
    }

    pub fn remember(&self, request: RememberRequest) -> Result<RememberResult, PidgesError> {
        names::validate_name("collection", &request.collection)?;
        names::validate_name("key", &request.key)?;
        names::validate_name("updated_by", &request.updated_by)?;
        limits::validate_subject(&request.subject)?;
        let body = request.body.unwrap_or_default();
        limits::validate_body(&body)?;
        memory::validate_tags(&request.tags)?;
        limits::validate_sources(&request.sources)?;
        if let Some(data) = &request.data {
            limits::validate_data(data)?;
        }
        if let Some(rev) = &request.supersedes_expected_revision {
            names::validate_name("supersedes_expected_revision", rev)?;
            if request.supersedes.is_none() {
                return Err(PidgesError::invalid_argument(
                    "supersedes_expected_revision requires supersedes",
                ));
            }
        }

        self.sync_index_if_needed()?;
        let _lock = self.lock()?;
        self.invalidate_scan_cache();
        self.git.check_fatal_files()?;
        self.git.recover_dirty_entries(None)?;

        let collection_dir = self.existing_collection(&request.collection)?;
        let existing_target = collection_dir
            .as_ref()
            .map(|directory| directory.join(format!("{}.md", request.key)));
        let existing = match &existing_target {
            Some(path) => read_optional_memory(path, &request.collection, &request.key)?,
            None => None,
        };
        if let Some(existing) = &existing {
            if existing.content.status != Status::Active {
                return Err(PidgesError::invalid_argument(
                    "cannot update a superseded or deprecated memory; create a new memory or supersede an active one",
                ));
            }
        }
        let current_revision = existing.as_ref().map(|memory| memory.revision.clone());
        check_expected(
            request.expected_revision.as_ref(),
            current_revision.as_deref(),
        )?;

        let similar_entries = self.similar_entries(
            &request.collection,
            &request.key,
            &request.subject,
            &request.tags,
        )?;

        let (old_memory, supersedes_path) = if let Some(reference) = &request.supersedes {
            let (old_collection, old_key) = parse_ref(reference)?;
            if old_collection == request.collection && old_key == request.key {
                return Err(PidgesError::invalid_argument(
                    "a memory cannot supersede itself",
                ));
            }
            let old_path = self
                .existing_collection(&old_collection)?
                .map(|directory| directory.join(format!("{old_key}.md")))
                .ok_or_else(|| {
                    PidgesError::invalid_argument(format!(
                        "supersedes target does not exist: {reference}"
                    ))
                })?;
            let old =
                read_optional_memory(&old_path, &old_collection, &old_key)?.ok_or_else(|| {
                    PidgesError::invalid_argument(format!(
                        "supersedes target does not exist: {reference}"
                    ))
                })?;
            if old.content.status != Status::Active {
                return Err(PidgesError::invalid_argument(
                    "supersedes target must be active",
                ));
            }
            if let Some(expected) = &request.supersedes_expected_revision {
                if &old.revision != expected {
                    return Err(PidgesError::stale_revision(format!(
                        "supersedes target has revision {}, not {expected}",
                        old.revision
                    )));
                }
            }
            (Some(old), Some((old_collection, old_key, old_path)))
        } else {
            (None, None)
        };

        let now = Utc::now();
        let updated_at = time::format_time(&now);
        // A supersession link is historical provenance, not content: keep it
        // when a replacement memory is updated without an explicit new target.
        let supersedes = request.supersedes.clone().or_else(|| {
            existing
                .as_ref()
                .and_then(|memory| memory.content.supersedes.clone())
        });
        let new_content = memory::render(&memory::MemoryDoc {
            key: &request.key,
            subject: &request.subject,
            kind: request.kind,
            status: Status::Active,
            tags: &request.tags,
            sources: &request.sources,
            data: request.data.as_ref(),
            updated_by: &request.updated_by,
            updated_at: &updated_at,
            supersedes: supersedes.as_deref(),
            superseded_by: None,
            deprecated_reason: None,
            body: &body,
        });
        limits::validate_rendered_document(&new_content)?;
        let new_revision = sha256_hex(new_content.as_bytes());
        let ref_string = names::memory_ref(&request.collection, &request.key);

        if let Some((old_collection, old_key, old_path)) = supersedes_path {
            let old_memory = old_memory.expect("supersedes target loaded above");
            let old_content = memory::render(&memory::MemoryDoc {
                key: &old_key,
                subject: &old_memory.content.subject,
                kind: old_memory.content.kind,
                status: Status::Superseded,
                tags: &old_memory.content.tags,
                sources: &old_memory.content.sources,
                data: old_memory.content.data.as_ref(),
                updated_by: &request.updated_by,
                updated_at: &updated_at,
                supersedes: old_memory.content.supersedes.as_deref(),
                superseded_by: Some(&ref_string),
                deprecated_reason: None,
                body: &old_memory.content.body,
            });
            limits::validate_rendered_document(&old_content)?;
            let old_revision = sha256_hex(old_content.as_bytes());
            let collection_dir = self.ensure_collection(&request.collection)?;
            let target = collection_dir.join(format!("{}.md", request.key));
            publish_pair(
                &target,
                new_content.as_bytes(),
                existing.as_ref(),
                &old_path,
                old_content.as_bytes(),
            )?;
            self.git.commit_supersede(
                &format!("{}/{}.md", request.collection, request.key),
                &format!("{old_collection}/{old_key}.md"),
                &request.updated_by,
                &request.subject,
            )?;
            let state_new = file_state(&self.vault, &target)?;
            let state_old = file_state(&self.vault, &old_path)?;
            let mut index = self
                .index
                .lock()
                .map_err(|_| PidgesError::internal("search index is poisoned"))?;
            let index_result = index
                .upsert(
                    &IndexEntry {
                        collection: request.collection.clone(),
                        key: request.key.clone(),
                        subject: request.subject.clone(),
                        kind: request.kind.as_str().to_string(),
                        status: Status::Active.as_str().to_string(),
                        tags: request.tags.clone(),
                        sources: request.sources.clone(),
                        updated_by: request.updated_by.clone(),
                        updated_at: updated_at.clone(),
                        revision: new_revision.clone(),
                        body: body.clone(),
                    },
                    &state_new,
                )
                .and_then(|()| {
                    index.upsert(
                        &IndexEntry {
                            collection: old_collection.clone(),
                            key: old_key.clone(),
                            subject: old_memory.content.subject.clone(),
                            kind: old_memory.content.kind.as_str().to_string(),
                            status: Status::Superseded.as_str().to_string(),
                            tags: old_memory.content.tags.clone(),
                            sources: old_memory.content.sources.clone(),
                            updated_by: request.updated_by.clone(),
                            updated_at: updated_at.clone(),
                            revision: old_revision.clone(),
                            body: old_memory.content.body.clone(),
                        },
                        &state_old,
                    )
                });
            return Ok(RememberResult {
                reference: ref_string,
                revision: new_revision,
                updated_at,
                similar_entries,
                index_stale: index_result.is_err(),
            });
        }

        let collection_dir = self.ensure_collection(&request.collection)?;
        let target = collection_dir.join(format!("{}.md", request.key));
        write_replacement(&target, new_content.as_bytes())?;
        self.git.commit_remember(
            &format!("{}/{}.md", request.collection, request.key),
            &request.updated_by,
            &request.subject,
        )?;
        let state = file_state(&self.vault, &target)?;
        let index_result = self
            .index
            .lock()
            .map_err(|_| PidgesError::internal("search index is poisoned"))?
            .upsert(
                &IndexEntry {
                    collection: request.collection.clone(),
                    key: request.key.clone(),
                    subject: request.subject.clone(),
                    kind: request.kind.as_str().to_string(),
                    status: Status::Active.as_str().to_string(),
                    tags: request.tags.clone(),
                    sources: request.sources.clone(),
                    updated_by: request.updated_by.clone(),
                    updated_at: updated_at.clone(),
                    revision: new_revision.clone(),
                    body,
                },
                &state,
            );
        Ok(RememberResult {
            reference: ref_string,
            revision: new_revision,
            updated_at,
            similar_entries,
            index_stale: index_result.is_err(),
        })
    }

    pub fn recall(&self, request: RecallRequest) -> Result<RecallResult, PidgesError> {
        if let Some(collection) = &request.collection {
            names::validate_name("collection", collection)?;
        }
        memory::validate_tags(&request.tags)?;
        let limit = limits::page_limit(
            request.limit,
            limits::DEFAULT_RECALL_LIMIT,
            limits::MAX_RECALL_LIMIT,
        )?;
        let max_chars = limits::recall_chars(request.max_chars)?;
        self.sync_index_if_needed()?;

        let filters = RememberFilters {
            collection: request.collection.clone(),
            include_global: request.include_global,
            kinds: request
                .kinds
                .iter()
                .map(|kind| kind.as_str().to_string())
                .collect(),
            tags: request.tags,
            status: request.status,
        };
        let index = self
            .index
            .lock()
            .map_err(|_| PidgesError::internal("search index is poisoned"))?;
        let (hits, total) = index.recall(request.query.as_deref(), &filters, limit, None)?;
        let corrupt_count = index.corrupt_count()?;
        drop(index);

        let now = Utc::now();
        let mut memories = Vec::new();
        let mut used = 0usize;
        for hit in hits {
            let overhead = recall_item_overhead(&hit);
            if used + overhead >= max_chars {
                break;
            }
            let remaining = max_chars - used - overhead;
            if remaining < 40 {
                break;
            }
            let mut snippet = make_snippet(&hit.body, request.query.as_deref());
            if snippet.len() > remaining {
                snippet = truncate_chars(&snippet, remaining);
            }
            used += overhead + snippet.len();
            memories.push(to_recall_item(&hit, snippet, now));
            if used >= max_chars {
                break;
            }
        }

        Ok(RecallResult {
            memories,
            total_matches: total,
            corrupt_count,
            index_stale: false,
        })
    }

    pub fn get(&self, collection: &str, key: &str) -> Result<Option<MemoryRecord>, PidgesError> {
        names::validate_name("collection", collection)?;
        names::validate_name("key", key)?;
        let Some(directory) = self.existing_collection(collection)? else {
            return Ok(None);
        };
        let path = directory.join(format!("{key}.md"));
        let Some(memory) = read_optional_memory(&path, collection, key)? else {
            return Ok(None);
        };
        Ok(Some(to_record(collection, key, &memory)))
    }

    pub fn forget(&self, request: ForgetRequest) -> Result<ForgetResult, PidgesError> {
        names::validate_name("collection", &request.collection)?;
        names::validate_name("key", &request.key)?;
        names::validate_name("updated_by", &request.updated_by)?;
        if let Some(reason) = &request.reason {
            limits::validate_deprecated_reason(reason)?;
            if request.mode == ForgetMode::Delete {
                return Err(PidgesError::invalid_argument(
                    "reason is only valid when deprecating",
                ));
            }
        }
        let _lock = self.lock()?;
        self.invalidate_scan_cache();
        self.git.check_fatal_files()?;
        self.git.recover_dirty_entries(None)?;
        let Some(directory) = self.existing_collection(&request.collection)? else {
            return Ok(not_found_result());
        };
        let path = directory.join(format!("{}.md", request.key));
        let Some(existing) = read_optional_memory(&path, &request.collection, &request.key)? else {
            return Ok(not_found_result());
        };
        if let Some(expected) = &request.expected_revision {
            if &existing.revision != expected {
                return Err(PidgesError::stale_revision(format!(
                    "memory has revision {}, not {expected}",
                    existing.revision
                )));
            }
        }
        let relative = format!("{}/{}.md", request.collection, request.key);
        match request.mode {
            ForgetMode::Deprecate => {
                if existing.content.status == Status::Superseded {
                    return Err(PidgesError::invalid_argument(
                        "cannot deprecate a superseded memory",
                    ));
                }
                if existing.content.status == Status::Deprecated {
                    return Ok(ForgetResult {
                        changed: false,
                        status: Status::Deprecated.as_str().to_string(),
                        revision: Some(existing.revision),
                        index_stale: false,
                    });
                }
                let now = Utc::now();
                let updated_at = time::format_time(&now);
                let content = memory::render(&memory::MemoryDoc {
                    key: &request.key,
                    subject: &existing.content.subject,
                    kind: existing.content.kind,
                    status: Status::Deprecated,
                    tags: &existing.content.tags,
                    sources: &existing.content.sources,
                    data: existing.content.data.as_ref(),
                    updated_by: &request.updated_by,
                    updated_at: &updated_at,
                    supersedes: existing.content.supersedes.as_deref(),
                    superseded_by: existing.content.superseded_by.as_deref(),
                    deprecated_reason: request.reason.as_deref(),
                    body: &existing.content.body,
                });
                limits::validate_rendered_document(&content)?;
                let revision = sha256_hex(content.as_bytes());
                write_replacement(&path, content.as_bytes())?;
                self.git.commit_deprecate(&relative, &request.updated_by)?;
                let state = file_state(&self.vault, &path)?;
                let index_result = self
                    .index
                    .lock()
                    .map_err(|_| PidgesError::internal("search index is poisoned"))?
                    .upsert(
                        &entry_from_memory(
                            &request.collection,
                            &request.key,
                            &existing.content,
                            Status::Deprecated,
                            &request.updated_by,
                            &updated_at,
                            &revision,
                        ),
                        &state,
                    );
                Ok(ForgetResult {
                    changed: true,
                    status: Status::Deprecated.as_str().to_string(),
                    revision: Some(revision),
                    index_stale: index_result.is_err(),
                })
            }
            ForgetMode::Delete => {
                remove_file(&path)?;
                self.git.commit_delete(&relative, &request.updated_by)?;
                let mut index = self
                    .index
                    .lock()
                    .map_err(|_| PidgesError::internal("search index is poisoned"))?;
                let index_result = index
                    .delete(&request.collection, &request.key)
                    .and_then(|()| index.delete_path(&relative));
                Ok(ForgetResult {
                    changed: true,
                    status: "deleted".to_string(),
                    revision: None,
                    index_stale: index_result.is_err(),
                })
            }
        }
    }

    pub fn list(
        &self,
        collection: Option<&str>,
        limit: Option<u64>,
        cursor: Option<&str>,
    ) -> Result<ListResult, PidgesError> {
        let limit = limits::page_limit(limit, limits::DEFAULT_LIST_LIMIT, limits::MAX_LIST_LIMIT)?;
        if let Some(cursor) = cursor {
            names::validate_name("cursor", cursor)?;
        }
        let Some(collection) = collection else {
            let mut collections = Vec::new();
            let read_dir = match fs::read_dir(&self.vault) {
                Ok(read_dir) => read_dir,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(ListResult {
                        collections: Some(Vec::new()),
                        entries: None,
                        errors: Vec::new(),
                        next_cursor: None,
                    })
                }
                Err(error) => {
                    return Err(PidgesError::io("cannot list the vault", error));
                }
            };
            for entry in read_dir {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => {
                        return Err(PidgesError::io("cannot list the vault", error));
                    }
                };
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                let metadata = match fs::symlink_metadata(entry.path()) {
                    Ok(metadata) => metadata,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => {
                        return Err(PidgesError::io("cannot inspect a collection", error));
                    }
                };
                if is_link_like(&metadata)
                    || !metadata.is_dir()
                    || names::validate_name("collection", &name).is_err()
                {
                    continue;
                }
                collections.push(name);
            }
            collections.sort();
            if let Some(cursor) = cursor {
                collections.retain(|name| name.as_str() > cursor);
            }
            let next_cursor = if collections.len() > limit {
                collections.truncate(limit);
                collections.last().cloned()
            } else {
                None
            };
            return Ok(ListResult {
                collections: Some(collections),
                entries: None,
                errors: Vec::new(),
                next_cursor,
            });
        };

        names::validate_name("collection", collection)?;
        let Some(directory) = self.existing_collection(collection)? else {
            return Ok(ListResult {
                collections: None,
                entries: Some(Vec::new()),
                errors: Vec::new(),
                next_cursor: None,
            });
        };
        let read_dir = fs::read_dir(&directory)
            .map_err(|error| PidgesError::io("cannot list the collection", error))?;
        let mut entries = Vec::new();
        let mut errors = Vec::new();
        for entry in read_dir {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::io("cannot list the collection", error));
                }
            };
            let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(key) = file_name.strip_suffix(".md") else {
                continue;
            };
            if names::validate_name("key", key).is_err() {
                continue;
            }
            let metadata = match fs::symlink_metadata(entry.path()) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::io("cannot inspect a memory", error));
                }
            };
            if is_link_like(&metadata) || !metadata.is_file() {
                continue;
            }
            match read_memory(&entry.path(), collection, key) {
                Ok(memory) => entries.push(MemorySummary {
                    reference: names::memory_ref(collection, key),
                    collection: collection.to_string(),
                    key: key.to_string(),
                    subject: memory.content.subject,
                    kind: memory.content.kind.as_str().to_string(),
                    status: memory.content.status.as_str().to_string(),
                    updated_at: time::format_time(&memory.content.updated_at),
                    revision: memory.revision,
                }),
                Err(error) => errors.push(ListError {
                    key: key.to_string(),
                    code: error.code.as_str().to_string(),
                    message: error.message,
                }),
            }
        }
        entries.sort_by(|left, right| left.key.cmp(&right.key));
        if let Some(cursor) = cursor {
            entries.retain(|entry| entry.key.as_str() > cursor);
        }
        let next_cursor = if entries.len() > limit {
            entries.truncate(limit);
            entries.last().map(|entry| entry.key.clone())
        } else {
            None
        };
        Ok(ListResult {
            collections: None,
            entries: Some(entries),
            errors,
            next_cursor,
        })
    }

    fn similar_entries(
        &self,
        collection: &str,
        key: &str,
        subject: &str,
        tags: &[String],
    ) -> Result<Vec<SimilarEntry>, PidgesError> {
        let index = self
            .index
            .lock()
            .map_err(|_| PidgesError::internal("search index is poisoned"))?;
        let filters = RememberFilters {
            collection: Some(collection.to_string()),
            include_global: false,
            kinds: Vec::new(),
            tags: Vec::new(),
            status: Status::Active,
        };
        let mut text = subject.to_string();
        for tag in tags {
            text.push(' ');
            text.push_str(tag);
        }
        let (hits, _) = index.recall(Some(&text), &filters, 8, Some((collection, key)))?;
        let mut similar = hits
            .into_iter()
            .filter_map(|hit| {
                let score = similarity_score(subject, tags, &hit.subject, &hit.tags);
                if score < 0.2 {
                    return None;
                }
                Some(SimilarEntry {
                    reference: names::memory_ref(&hit.collection, &hit.key),
                    score,
                    subject: hit.subject,
                    updated_at: hit.updated_at,
                })
            })
            .collect::<Vec<_>>();
        similar.sort_by(|left, right| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        similar.truncate(3);
        Ok(similar)
    }

    fn sync_index_if_needed(&self) -> Result<(), PidgesError> {
        if self.index_is_known_clean() {
            return Ok(());
        }
        let index_empty = self
            .index
            .lock()
            .map_err(|_| PidgesError::internal("search index is poisoned"))?
            .is_empty()?;
        if index_empty {
            let _lock = self.lock()?;
            let current = self.scan_states()?;
            return self.rebuild_index(&current);
        }

        let current = self.scan_states_cached()?;
        if self.index_is_current(&current)? {
            self.mark_index_clean();
            return Ok(());
        }
        let _lock = self.lock()?;
        let current = self.scan_states()?;
        if self.index_is_current(&current)? {
            self.mark_index_clean();
            return Ok(());
        }
        self.rebuild_index(&current)
    }

    fn index_is_known_clean(&self) -> bool {
        self.clean_cache
            .lock()
            .ok()
            .and_then(|clean| *clean)
            .is_some_and(|clean| clean.elapsed() < SCAN_CACHE_TTL)
    }

    fn mark_index_clean(&self) {
        if let Ok(mut clean) = self.clean_cache.lock() {
            *clean = Some(std::time::Instant::now());
        }
    }

    fn scan_states_cached(&self) -> Result<BTreeMap<String, FileState>, PidgesError> {
        let mut cache = self
            .scan_cache
            .lock()
            .map_err(|_| PidgesError::internal("scan cache is poisoned"))?;
        if let Some((cached_at, states)) = &*cache {
            if cached_at.elapsed() < SCAN_CACHE_TTL {
                return Ok(states.clone());
            }
        }
        let states = self.scan_states()?;
        *cache = Some((std::time::Instant::now(), states.clone()));
        Ok(states)
    }

    fn set_scan_cache(&self, states: BTreeMap<String, FileState>) {
        if let Ok(mut cache) = self.scan_cache.lock() {
            *cache = Some((std::time::Instant::now(), states));
        }
        self.mark_index_clean();
    }

    fn invalidate_scan_cache(&self) {
        if let Ok(mut cache) = self.scan_cache.lock() {
            *cache = None;
        }
        if let Ok(mut clean) = self.clean_cache.lock() {
            *clean = None;
        }
    }

    fn index_is_current(&self, current: &BTreeMap<String, FileState>) -> Result<bool, PidgesError> {
        let index = self
            .index
            .lock()
            .map_err(|_| PidgesError::internal("search index is poisoned"))?;
        let stored = index.file_states()?;
        if stored.len() != current.len() {
            return Ok(false);
        }
        for (path, state) in current {
            if stored.get(path) != Some(&(state.len, state.mtime_nanos)) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn rebuild_index(&self, states: &BTreeMap<String, FileState>) -> Result<(), PidgesError> {
        let mut jobs = Vec::with_capacity(states.len());
        for (relative, state) in states {
            let Some((collection, key, path)) = self.path_for_relative(relative)? else {
                continue;
            };
            jobs.push((
                relative.clone(),
                collection.to_string(),
                key.to_string(),
                path,
                state.len,
            ));
        }

        let workers = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(1)
            .clamp(1, 8)
            .min(jobs.len().max(1));
        let mut results = Vec::with_capacity(jobs.len());
        if workers == 1 {
            for (relative, collection, key, path, len) in &jobs {
                results.push((
                    relative.clone(),
                    collection.clone(),
                    read_memory_fast(path, collection, key, *len),
                ));
            }
        } else {
            std::thread::scope(|scope| {
                let chunk_size = jobs.len().div_ceil(workers);
                let mut handles = Vec::with_capacity(workers);
                for chunk in jobs.chunks(chunk_size) {
                    handles.push(scope.spawn(move || {
                        chunk
                            .iter()
                            .map(|(relative, collection, key, path, len)| {
                                (
                                    relative.clone(),
                                    collection.clone(),
                                    read_memory_fast(path, collection, key, *len),
                                )
                            })
                            .collect::<Vec<_>>()
                    }));
                }
                for handle in handles {
                    results.extend(handle.join().expect("index rebuild worker panicked"));
                }
            });
        }

        let mut entries = Vec::with_capacity(results.len());
        let mut errors = Vec::new();
        for (relative, collection, result) in results {
            match result {
                Ok(memory) => entries.push(entry_from_memory(
                    &collection,
                    &memory.content.key,
                    &memory.content,
                    memory.content.status,
                    &memory.content.updated_by,
                    &time::format_time(&memory.content.updated_at),
                    &memory.revision,
                )),
                Err(error) => errors.push(IndexErrorRow {
                    path: relative,
                    code: error.code.as_str().to_string(),
                    message: error.message,
                }),
            }
        }
        let cached_states = states.clone();
        let states: Vec<FileState> = states.values().cloned().collect();
        let result = self
            .index
            .lock()
            .map_err(|_| PidgesError::internal("search index is poisoned"))?
            .rebuild(&entries, &states, &errors);
        if result.is_ok() {
            self.set_scan_cache(cached_states);
        }
        result
    }

    fn scan_states(&self) -> Result<BTreeMap<String, FileState>, PidgesError> {
        let mut states = BTreeMap::new();
        let read_dir = match fs::read_dir(&self.vault) {
            Ok(read_dir) => read_dir,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(states),
            Err(error) => {
                return Err(PidgesError::io("cannot scan the vault", error));
            }
        };
        for collection in read_dir {
            let collection = match collection {
                Ok(collection) => collection,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::io("cannot scan the vault", error));
                }
            };
            let Some(collection_name) = collection.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if names::validate_name("collection", &collection_name).is_err() {
                continue;
            }
            let metadata = match collection.metadata() {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::io("cannot scan the vault", error));
                }
            };
            if is_link_like(&metadata) || !metadata.is_dir() {
                continue;
            }
            let files = match fs::read_dir(collection.path()) {
                Ok(files) => files,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::io("cannot scan the vault", error));
                }
            };
            for file in files {
                let file = match file {
                    Ok(file) => file,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => {
                        return Err(PidgesError::io("cannot scan the vault", error));
                    }
                };
                let Some(file_name) = file.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                let Some(key) = file_name.strip_suffix(".md") else {
                    continue;
                };
                if names::validate_name("key", key).is_err() {
                    continue;
                }
                let metadata = match file.metadata() {
                    Ok(metadata) => metadata,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => {
                        return Err(PidgesError::io("cannot scan the vault", error));
                    }
                };
                if is_link_like(&metadata) || !metadata.is_file() {
                    continue;
                }
                let relative = format!("{collection_name}/{file_name}");
                states.insert(
                    relative.clone(),
                    file_state_from_metadata(&relative, &metadata)?,
                );
            }
        }
        Ok(states)
    }

    fn path_for_relative<'a>(
        &self,
        relative: &'a str,
    ) -> Result<Option<(&'a str, &'a str, PathBuf)>, PidgesError> {
        let Some((collection, file_name)) = relative.split_once('/') else {
            return Ok(None);
        };
        let Some(key) = file_name.strip_suffix(".md") else {
            return Ok(None);
        };
        if names::validate_name("collection", collection).is_err()
            || names::validate_name("key", key).is_err()
        {
            return Ok(None);
        }
        Ok(Some((
            collection,
            key,
            self.vault.join(collection).join(file_name),
        )))
    }

    fn ensure_collection(&self, collection: &str) -> Result<PathBuf, PidgesError> {
        names::validate_name("collection", collection)?;
        let path = self.vault.join(collection);
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if is_link_like(&metadata) || !metadata.is_dir() {
                    return Err(PidgesError::invalid_path(format!(
                        "collection is not a real directory: {}",
                        path.display()
                    )));
                }
                verify_exact_case(&self.vault, collection)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&path).map_err(|error| {
                    PidgesError::io(&format!("cannot create {}", path.display()), error)
                })?;
                let metadata = fs::symlink_metadata(&path).map_err(|error| {
                    PidgesError::io(&format!("cannot inspect {}", path.display()), error)
                })?;
                if is_link_like(&metadata) || !metadata.is_dir() {
                    return Err(PidgesError::invalid_path(format!(
                        "collection is not a real directory: {}",
                        path.display()
                    )));
                }
            }
            Err(error) => {
                return Err(PidgesError::io(
                    &format!("cannot inspect {}", path.display()),
                    error,
                ));
            }
        }
        Ok(path)
    }

    fn existing_collection(&self, collection: &str) -> Result<Option<PathBuf>, PidgesError> {
        names::validate_name("collection", collection)?;
        let path = self.vault.join(collection);
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if is_link_like(&metadata) || !metadata.is_dir() {
                    return Err(PidgesError::invalid_path(format!(
                        "collection is not a real directory: {}",
                        path.display()
                    )));
                }
                verify_exact_case(&self.vault, collection)?;
                Ok(Some(path))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(PidgesError::io(
                &format!("cannot inspect {}", path.display()),
                error,
            )),
        }
    }
}

struct LoadedMemory {
    content: MemoryContent,
    revision: String,
    raw: Vec<u8>,
}

fn read_optional_memory(
    path: &Path,
    collection: &str,
    key: &str,
) -> Result<Option<LoadedMemory>, PidgesError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if is_link_like(&metadata) || !metadata.is_file() {
                return Err(PidgesError::invalid_path(format!(
                    "memory is not a real file: {}",
                    path.display()
                )));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(PidgesError::io(
                &format!("cannot inspect {}", path.display()),
                error,
            ));
        }
    }
    read_memory(path, collection, key).map(Some)
}

fn read_memory(path: &Path, collection: &str, key: &str) -> Result<LoadedMemory, PidgesError> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| PidgesError::io(&format!("cannot inspect {}", path.display()), error))?;
    if is_link_like(&metadata) || !metadata.is_file() {
        return Err(PidgesError::invalid_path(format!(
            "memory is not a real file: {}",
            path.display()
        )));
    }
    if metadata.len() > limits::FILE_SIZE_LIMIT as u64 {
        return Err(PidgesError::too_large(format!(
            "{} is {} bytes; the maximum is {}",
            path.display(),
            metadata.len(),
            limits::FILE_SIZE_LIMIT
        )));
    }
    let bytes = fs::read(path)
        .map_err(|error| PidgesError::io(&format!("cannot read {}", path.display()), error))?;
    parse_memory_bytes(path, collection, key, bytes)
}

/// Used by index rebuilds, where the path was already checked by the vault scan
/// and the extra per-file metadata call is measurable on large stores.
fn read_memory_fast(
    path: &Path,
    collection: &str,
    key: &str,
    expected_len: i64,
) -> Result<LoadedMemory, PidgesError> {
    if expected_len > limits::FILE_SIZE_LIMIT as i64 {
        return Err(PidgesError::too_large(format!(
            "{} is larger than {} bytes",
            path.display(),
            limits::FILE_SIZE_LIMIT
        )));
    }
    let bytes = fs::read(path)
        .map_err(|error| PidgesError::io(&format!("cannot read {}", path.display()), error))?;
    if bytes.len() > limits::FILE_SIZE_LIMIT {
        return Err(PidgesError::too_large(format!(
            "{} is larger than {} bytes",
            path.display(),
            limits::FILE_SIZE_LIMIT
        )));
    }
    parse_memory_bytes(path, collection, key, bytes)
}

fn parse_memory_bytes(
    path: &Path,
    collection: &str,
    key: &str,
    bytes: Vec<u8>,
) -> Result<LoadedMemory, PidgesError> {
    let revision = sha256_hex(&bytes);
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| PidgesError::yaml(format!("{} is not valid UTF-8", path.display())))?;
    let content = MemoryContent::parse(text)?;
    if content.key != key {
        return Err(PidgesError::yaml(format!(
            "{}: front matter key {:?} does not match filename",
            path.display(),
            content.key
        )));
    }
    if names::validate_name("collection", collection).is_err() {
        return Err(PidgesError::invalid_name("invalid collection"));
    }
    Ok(LoadedMemory {
        content,
        revision,
        raw: bytes,
    })
}

fn to_record(collection: &str, key: &str, memory: &LoadedMemory) -> MemoryRecord {
    MemoryRecord {
        reference: names::memory_ref(collection, key),
        collection: collection.to_string(),
        key: key.to_string(),
        subject: memory.content.subject.clone(),
        kind: memory.content.kind.as_str().to_string(),
        status: memory.content.status.as_str().to_string(),
        tags: memory.content.tags.clone(),
        sources: memory.content.sources.clone(),
        data: memory.content.data.clone(),
        updated_by: memory.content.updated_by.clone(),
        updated_at: time::format_time(&memory.content.updated_at),
        supersedes: memory.content.supersedes.clone(),
        superseded_by: memory.content.superseded_by.clone(),
        deprecated_reason: memory.content.deprecated_reason.clone(),
        body: memory.content.body.clone(),
        revision: memory.revision.clone(),
    }
}

fn entry_from_memory(
    collection: &str,
    key: &str,
    content: &MemoryContent,
    status: Status,
    updated_by: &str,
    updated_at: &str,
    revision: &str,
) -> IndexEntry {
    IndexEntry {
        collection: collection.to_string(),
        key: key.to_string(),
        subject: content.subject.clone(),
        kind: content.kind.as_str().to_string(),
        status: status.as_str().to_string(),
        tags: content.tags.clone(),
        sources: content.sources.clone(),
        updated_by: updated_by.to_string(),
        updated_at: updated_at.to_string(),
        revision: revision.to_string(),
        body: content.body.clone(),
    }
}

fn recall_item_overhead(hit: &IndexedMemory) -> usize {
    let tags = hit.tags.iter().map(|tag| tag.len() + 4).sum::<usize>();
    let sources = hit
        .sources
        .iter()
        .map(|source| source.len() + 4)
        .sum::<usize>();
    hit.collection.len()
        + hit.key.len()
        + hit.subject.len()
        + hit.updated_by.len()
        + hit.updated_at.len()
        + tags
        + sources
        + 160
}

fn to_recall_item(hit: &IndexedMemory, snippet: String, now: chrono::DateTime<Utc>) -> RecallItem {
    let updated_at = time::parse_time(&hit.updated_at).unwrap_or(now);
    let stale = Kind::parse(&hit.kind)
        .map(|kind| kind.is_stale(updated_at, now))
        .unwrap_or(false);
    RecallItem {
        reference: names::memory_ref(&hit.collection, &hit.key),
        collection: hit.collection.clone(),
        key: hit.key.clone(),
        kind: hit.kind.clone(),
        status: hit.status.clone(),
        subject: hit.subject.clone(),
        snippet,
        tags: hit.tags.clone(),
        sources: hit.sources.clone(),
        updated_by: hit.updated_by.clone(),
        updated_at: hit.updated_at.clone(),
        stale,
    }
}

fn check_expected(
    expected: Option<&Option<String>>,
    current: Option<&str>,
) -> Result<(), PidgesError> {
    match expected {
        None => Ok(()),
        Some(None) => {
            if current.is_some() {
                Err(PidgesError::stale_revision(
                    "memory already exists; expected_revision was null",
                ))
            } else {
                Ok(())
            }
        }
        Some(Some(expected)) => match current {
            Some(current) if current == expected => Ok(()),
            Some(current) => Err(PidgesError::stale_revision(format!(
                "memory has revision {current}, not {expected}"
            ))),
            None => Err(PidgesError::stale_revision(format!(
                "memory does not exist; expected revision {expected} not found"
            ))),
        },
    }
}

fn parse_ref(reference: &str) -> Result<(String, String), PidgesError> {
    let Some((collection, key)) = reference.split_once('/') else {
        return Err(PidgesError::invalid_argument(
            "ref must have the form <collection>/<key>",
        ));
    };
    if key.contains('/') {
        return Err(PidgesError::invalid_argument(
            "ref must have the form <collection>/<key>",
        ));
    }
    names::validate_name("collection", collection)?;
    names::validate_name("key", key)?;
    Ok((collection.to_string(), key.to_string()))
}

fn not_found_result() -> ForgetResult {
    ForgetResult {
        changed: false,
        status: "not_found".to_string(),
        revision: None,
        index_stale: false,
    }
}

fn write_replacement(path: &Path, content: &[u8]) -> Result<(), PidgesError> {
    let temp = write_temp(path, content)?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(PidgesError::storage(format!(
            "cannot replace {}: {error}",
            path.display()
        )));
    }
    Ok(())
}

/// Writes and flushes both temporary files before publishing either, then
/// renames them in order. If the second publication fails, the first is
/// restored from its previous bytes best-effort.
fn publish_pair(
    first_path: &Path,
    first_content: &[u8],
    first_previous: Option<&LoadedMemory>,
    second_path: &Path,
    second_content: &[u8],
) -> Result<(), PidgesError> {
    let first_temp = write_temp(first_path, first_content)?;
    let second_temp = match write_temp(second_path, second_content) {
        Ok(temp) => temp,
        Err(error) => {
            let _ = fs::remove_file(&first_temp);
            return Err(error);
        }
    };
    if let Err(error) = fs::rename(&first_temp, first_path) {
        let _ = fs::remove_file(&first_temp);
        let _ = fs::remove_file(&second_temp);
        return Err(PidgesError::storage(format!(
            "cannot replace {}: {error}",
            first_path.display()
        )));
    }
    if let Err(error) = fs::rename(&second_temp, second_path) {
        let _ = fs::remove_file(&second_temp);
        let _ = restore_or_remove(first_path, first_previous);
        return Err(PidgesError::storage(format!(
            "cannot replace {}: {error}",
            second_path.display()
        )));
    }
    Ok(())
}

fn write_temp(path: &Path, content: &[u8]) -> Result<PathBuf, PidgesError> {
    let directory = path
        .parent()
        .ok_or_else(|| PidgesError::storage("memory path has no parent"))?;
    for _ in 0..8 {
        let temp = directory.join(format!(
            ".pidges-{}-{}.tmp",
            process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(PidgesError::io(
                    &format!("cannot create a temporary file in {}", directory.display()),
                    error,
                ));
            }
        };
        if let Err(error) = file.write_all(content).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(&temp);
            return Err(PidgesError::io(
                &format!("cannot write {}", temp.display()),
                error,
            ));
        }
        drop(file);
        return Ok(temp);
    }
    Err(PidgesError::storage(
        "could not allocate a temporary filename after 8 attempts",
    ))
}

fn restore_or_remove(path: &Path, previous: Option<&LoadedMemory>) -> Result<(), PidgesError> {
    if let Some(previous) = previous {
        write_replacement(path, &previous.raw)
    } else {
        remove_file(path)
    }
}

fn remove_file(path: &Path) -> Result<(), PidgesError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(PidgesError::io(
            &format!("cannot delete {}", path.display()),
            error,
        )),
    }
}

fn file_state(vault: &Path, path: &Path) -> Result<FileState, PidgesError> {
    let relative = path
        .strip_prefix(vault)
        .map_err(|_| PidgesError::storage("memory path is outside the vault"))?
        .to_string_lossy()
        .replace('\\', "/");
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| PidgesError::io(&format!("cannot inspect {}", path.display()), error))?;
    file_state_from_metadata(&relative, &metadata)
}

fn file_state_from_metadata(
    relative: &str,
    metadata: &fs::Metadata,
) -> Result<FileState, PidgesError> {
    let modified = metadata
        .modified()
        .map_err(|error| PidgesError::io(&format!("cannot read mtime for {relative}"), error))?;
    let mtime_nanos = modified
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as i64)
        .unwrap_or(0);
    Ok(FileState {
        path: relative.to_string(),
        len: metadata.len() as i64,
        mtime_nanos,
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = sha2::Sha256::digest(bytes);
    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest {
        text.push(HEX[(byte >> 4) as usize] as char);
        text.push(HEX[(byte & 0x0f) as usize] as char);
    }
    text
}

fn similarity_score(
    subject: &str,
    tags: &[String],
    candidate_subject: &str,
    candidate_tags: &[String],
) -> f64 {
    let left = lexical_tokens(subject);
    let right = lexical_tokens(candidate_subject);
    let subject_intersection = left.intersection(&right).count();
    if subject_intersection == 0 {
        return 0.0;
    }
    let subject_union = left.len() + right.len() - subject_intersection;
    let subject_score = subject_intersection as f64 / subject_union as f64;
    let tag_score = jaccard(&tag_tokens(tags), &tag_tokens(candidate_tags));
    (((subject_score * 0.75) + (tag_score * 0.25)) * 1000.0).round() / 1000.0
}

fn jaccard(left: &HashSet<String>, right: &HashSet<String>) -> f64 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let intersection = left.intersection(right).count();
    let union = left.len() + right.len() - intersection;
    intersection as f64 / union as f64
}

fn lexical_tokens(subject: &str) -> HashSet<String> {
    const STOPWORDS: [&str; 27] = [
        "the", "a", "an", "and", "or", "of", "to", "in", "on", "for", "with", "by", "as", "at",
        "from", "use", "using", "avoid", "set", "when", "is", "are", "be", "not", "no", "do",
        "does",
    ];
    subject
        .split(|character: char| !character.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_lowercase)
        .filter(|token| !STOPWORDS.contains(&token.as_str()))
        .collect()
}

fn tag_tokens(tags: &[String]) -> HashSet<String> {
    const GENERIC: [&str; 2] = ["topic", "env"];
    tags.iter()
        .flat_map(|tag| tag.split('/'))
        .map(str::to_lowercase)
        .filter(|token| !token.is_empty() && !GENERIC.contains(&token.as_str()))
        .collect()
}

fn make_snippet(body: &str, query: Option<&str>) -> String {
    let collapsed = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.len() <= 240 {
        return collapsed;
    }
    if let Some(query) = query {
        // ASCII case folding preserves byte offsets; non-ASCII tokens simply
        // do not receive query-centred snippets.
        let lower = collapsed.to_ascii_lowercase();
        if let Some(token) = query
            .split(|character: char| !character.is_alphanumeric())
            .find(|token| !token.is_empty())
        {
            if let Some(position) = lower.find(&token.to_ascii_lowercase()) {
                let mut start = position.saturating_sub(80);
                while !collapsed.is_char_boundary(start) {
                    start -= 1;
                }
                let mut end = (position + 160).min(collapsed.len());
                while !collapsed.is_char_boundary(end) {
                    end -= 1;
                }
                let mut snippet = collapsed[start..end].to_string();
                if start > 0 {
                    snippet.insert(0, '…');
                }
                if end < collapsed.len() {
                    snippet.push('…');
                }
                return snippet;
            }
        }
    }
    truncate_chars(&collapsed, 240)
}

fn truncate_chars(value: &str, maximum: usize) -> String {
    if value.len() <= maximum {
        return value.to_string();
    }
    // Reserve room for the ellipsis so the result never exceeds `maximum` bytes.
    let mut end = maximum.saturating_sub('…'.len_utf8()).min(value.len());
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &value[..end])
}

fn reject_v1_layout(root: &Path) -> Result<(), PidgesError> {
    for legacy in ["dm", "ch", "kb", ".kb.lock"] {
        if root.join(legacy).exists() {
            return Err(PidgesError::storage(format!(
                "the store contains v1 data ({}); pidges v2 requires a fresh store",
                root.join(legacy).display()
            )));
        }
    }
    Ok(())
}

fn ensure_real_directory(path: &Path) -> Result<(), PidgesError> {
    fs::create_dir_all(path)
        .map_err(|error| PidgesError::io(&format!("cannot create {}", path.display()), error))?;
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| PidgesError::io(&format!("cannot inspect {}", path.display()), error))?;
    if is_link_like(&metadata) || !metadata.is_dir() {
        return Err(PidgesError::invalid_path(format!(
            "{} must be a real directory",
            path.display()
        )));
    }
    Ok(())
}

fn lock_vault<'a>(root: &Path, mutex: &'a Mutex<()>) -> Result<VaultLock<'a>, PidgesError> {
    let guard = mutex
        .lock()
        .map_err(|_| PidgesError::internal("vault lock is poisoned"))?;
    let path = root.join(".vault.lock");
    match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            if is_link_like(&metadata) || !metadata.is_file() {
                return Err(PidgesError::invalid_path(format!(
                    "{} must be a regular file",
                    path.display()
                )));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(PidgesError::io(
                &format!("cannot inspect {}", path.display()),
                error,
            ));
        }
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| PidgesError::io("cannot open the vault lock", error))?;
    // Fully qualified: `File::lock` is inherent from Rust 1.89 and would otherwise be selected
    // in place of fs4's implementation.
    fs4::FileExt::lock(&file)
        .map_err(|error| PidgesError::io("cannot acquire the vault lock", error))?;
    Ok(VaultLock {
        _file: file,
        _guard: guard,
    })
}

fn open_index(root: &Path) -> Result<Index, PidgesError> {
    let path = root.join(".index.sqlite");
    let open = |path: &Path| -> Result<Index, PidgesError> {
        let index = Index::open(path)?;
        if !index.quick_check()? {
            return Err(PidgesError::index("index integrity check failed"));
        }
        Ok(index)
    };
    match open(&path) {
        Ok(index) => Ok(index),
        Err(_) => {
            remove_index_files(root);
            open(&path)
        }
    }
}

fn remove_index_files(root: &Path) {
    let _ = fs::remove_file(root.join(".index.sqlite"));
    let _ = fs::remove_file(root.join(".index.sqlite-wal"));
    let _ = fs::remove_file(root.join(".index.sqlite-shm"));
}

fn verify_exact_case(parent: &Path, component: &str) -> Result<(), PidgesError> {
    let read_dir = fs::read_dir(parent)
        .map_err(|error| PidgesError::io(&format!("cannot list {}", parent.display()), error))?;
    let mut case_collision = None;
    for entry in read_dir {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(PidgesError::io(
                    &format!("cannot list {}", parent.display()),
                    error,
                ));
            }
        };
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name == component {
            return Ok(());
        }
        if case_collision.is_none() && name.eq_ignore_ascii_case(component) {
            case_collision = Some(name);
        }
    }
    if let Some(name) = case_collision {
        return Err(PidgesError::storage(format!(
            "case-insensitive directory collision: {} conflicts with {component}",
            parent.join(name).display()
        )));
    }
    Ok(())
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArgument => "invalid_argument",
            Self::InvalidName => "invalid_name",
            Self::InvalidPath => "invalid_path",
            Self::InvalidData => "invalid_data",
            Self::TooLarge => "too_large",
            Self::StaleRevision => "stale_revision",
            Self::StorageError => "storage_error",
            Self::GitError => "git_error",
            Self::YamlError => "yaml_error",
            Self::IndexError => "index_error",
            Self::InternalError => "internal_error",
        }
    }
}
