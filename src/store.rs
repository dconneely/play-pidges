use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use chrono::Utc;
use fs4::fs_std::FileExt;
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use ulid::{Generator, Ulid};

use crate::error::PidgesError;
use crate::frontmatter::{self, KnowledgeDoc, MessageDoc};
use crate::fsutil::is_link_like;
use crate::git::GitKb;
use crate::limits::{
    self, DEFAULT_LIST_LIMIT, DEFAULT_READ_LIMIT, FILE_SIZE_LIMIT, KB_BODY_LIMIT, MAX_LIST_LIMIT,
    MAX_READ_LIMIT, MAX_WAIT_PATHS, MESSAGE_BODY_LIMIT,
};
use crate::names;
use crate::time;

pub struct Store {
    root: PathBuf,
    kb_mutex: Mutex<()>,
    git: Option<GitKb>,
    ulid_generator: Mutex<Generator>,
}

struct KbLock<'a> {
    // Fields drop in declaration order: release the OS lock before the mutex.
    _file: File,
    _guard: MutexGuard<'a, ()>,
}

#[derive(Debug, Clone)]
pub struct PostRequest {
    pub path: String,
    pub sent_by: String,
    pub subject: String,
    pub body: Option<String>,
    pub data: Option<Value>,
    pub ttl_hours: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct ReadRequest {
    pub path: String,
    pub limit: Option<u64>,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WaitRequest {
    pub paths: Vec<String>,
    pub after: Option<String>,
    pub timeout_seconds: Option<f64>,
    pub limit: Option<u64>,
}

pub(crate) struct ValidatedWait {
    paths: Vec<String>,
    after: Option<String>,
    limit: usize,
    timeout: Duration,
}

#[derive(Debug, Clone, Serialize)]
pub struct WaitResult {
    pub messages: Vec<Message>,
    pub cursor: Option<String>,
    pub timed_out: bool,
    pub cancelled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpectedRevision {
    Any,
    CreateOnly,
    Match(String),
}

#[derive(Debug, Clone)]
pub struct PutRequest {
    pub path: String,
    pub key: String,
    pub sent_by: String,
    pub subject: String,
    pub body: Option<String>,
    pub data: Option<Value>,
    pub expected_revision: ExpectedRevision,
}

#[derive(Debug, Clone, Serialize)]
pub struct PostResult {
    #[serde(rename = "ref")]
    pub reference: String,
    pub id: String,
    pub sent_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PutResult {
    #[serde(rename = "ref")]
    pub reference: String,
    pub revision: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeleteResult {
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReadResult {
    pub messages: Vec<Message>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ListResult {
    pub entries: Vec<String>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Message {
    #[serde(rename = "ref")]
    pub reference: String,
    pub id: String,
    pub sent_by: String,
    pub sent_at: String,
    pub subject: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    pub expires_at: String,
    pub revision: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct KnowledgeEntry {
    #[serde(rename = "ref")]
    pub reference: String,
    pub key: String,
    pub subject: String,
    pub updated_by: String,
    pub updated_at: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    pub revision: String,
}

impl Store {
    pub fn open(path: &Path, git_enabled: bool) -> Result<Self, PidgesError> {
        fs::create_dir_all(path)
            .map_err(|error| PidgesError::io("cannot create the storage root", error))?;
        let root = dunce::canonicalize(path)
            .map_err(|error| PidgesError::io("cannot resolve the storage root", error))?;
        let mut store = Self {
            root,
            kb_mutex: Mutex::new(()),
            git: None,
            ulid_generator: Mutex::new(Generator::new()),
        };
        cleanup_stale_files(&store.root, ".pidges-probe-", "");
        for namespace in ["dm", "ch", "kb"] {
            store.ensure_dir(&[namespace])?;
        }
        store.verify_writable()?;
        let git = {
            let _lock = store.kb_lock()?;
            if git_enabled {
                Some(GitKb::open(&store.root)?)
            } else {
                None
            }
        };
        store.git = git;
        Ok(store)
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn verify_writable(&self) -> Result<(), PidgesError> {
        let probe = self
            .root
            .join(format!(".pidges-probe-{}-{}", process::id(), Ulid::new()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .map_err(|error| PidgesError::io("storage root is not writable", error))?;
        file.write_all(b"ok")
            .map_err(|error| PidgesError::io("cannot write to the storage root", error))?;
        drop(file);
        let _ = remove_file_retry(&probe);
        Ok(())
    }

    fn ensure_dir(&self, components: &[&str]) -> Result<PathBuf, PidgesError> {
        let mut current = self.root.clone();
        for component in components {
            names::validate_name("path component", component)?;
            let parent = current.clone();
            current.push(component);
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    if is_link_like(&metadata) {
                        return Err(PidgesError::invalid_path(format!(
                            "symlinks are not allowed in the store: {}",
                            current.display()
                        )));
                    }
                    if !metadata.is_dir() {
                        return Err(PidgesError::storage(format!(
                            "expected a directory at {}",
                            current.display()
                        )));
                    }
                    verify_exact_case(&parent, component)?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    match fs::create_dir(&current) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(error) => {
                            return Err(PidgesError::io(
                                &format!("cannot create {}", current.display()),
                                error,
                            ))
                        }
                    }
                    let metadata = fs::symlink_metadata(&current).map_err(|error| {
                        PidgesError::io(&format!("cannot inspect {}", current.display()), error)
                    })?;
                    if is_link_like(&metadata) || !metadata.is_dir() {
                        return Err(PidgesError::invalid_path(format!(
                            "symlinks are not allowed in the store: {}",
                            current.display()
                        )));
                    }
                }
                Err(error) => {
                    return Err(PidgesError::io(
                        &format!("cannot inspect {}", current.display()),
                        error,
                    ))
                }
            }
        }
        Ok(current)
    }

    fn existing_dir(&self, components: &[&str]) -> Result<Option<PathBuf>, PidgesError> {
        let mut current = self.root.clone();
        for component in components {
            names::validate_name("path component", component)?;
            current.push(component);
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    if is_link_like(&metadata) {
                        return Err(PidgesError::invalid_path(format!(
                            "symlinks are not allowed in the store: {}",
                            current.display()
                        )));
                    }
                    if !metadata.is_dir() {
                        return Err(PidgesError::storage(format!(
                            "expected a directory at {}",
                            current.display()
                        )));
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(error) => {
                    return Err(PidgesError::io(
                        &format!("cannot inspect {}", current.display()),
                        error,
                    ))
                }
            }
        }
        Ok(Some(current))
    }

    fn kb_lock(&self) -> Result<KbLock<'_>, PidgesError> {
        let guard = self
            .kb_mutex
            .lock()
            .map_err(|_| PidgesError::internal("knowledge-base lock is poisoned"))?;
        let path = self.root.join(".kb.lock");
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if is_link_like(&metadata) {
                    return Err(PidgesError::invalid_path(format!(
                        "symlinks are not allowed in the store: {}",
                        path.display()
                    )));
                }
                if !metadata.is_file() {
                    return Err(PidgesError::storage(format!(
                        "expected a regular file at {}",
                        path.display()
                    )));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(PidgesError::io(
                    &format!("cannot inspect {}", path.display()),
                    error,
                ))
            }
        }
        let file = retry_io(|| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
        })
        .map_err(|error| PidgesError::io("cannot open the knowledge-base lock", error))?;
        retry_io(|| file.lock_exclusive())
            .map_err(|error| PidgesError::io("cannot acquire the knowledge-base lock", error))?;
        Ok(KbLock {
            _guard: guard,
            _file: file,
        })
    }

    fn read_limited(path: &Path) -> Result<Option<Vec<u8>>, PidgesError> {
        let metadata = match retry_io(|| fs::symlink_metadata(path)) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(PidgesError::io(
                    &format!("cannot inspect {}", path.display()),
                    error,
                ))
            }
        };
        if is_link_like(&metadata) {
            return Err(PidgesError::invalid_path(format!(
                "symlinks are not allowed in the store: {}",
                path.display()
            )));
        }
        if !metadata.is_file() {
            return Err(PidgesError::storage(format!(
                "expected a regular file at {}",
                path.display()
            )));
        }
        if metadata.len() > FILE_SIZE_LIMIT as u64 {
            return Err(PidgesError::too_large(format!(
                "{} is {} bytes; the maximum is {FILE_SIZE_LIMIT}",
                path.display(),
                metadata.len()
            )));
        }

        let file = match retry_io(|| File::open(path)) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(PidgesError::io(
                    &format!("cannot read {}", path.display()),
                    error,
                ))
            }
        };
        let handle_metadata = file.metadata().map_err(|error| {
            PidgesError::io(&format!("cannot inspect {}", path.display()), error)
        })?;
        if !handle_metadata.is_file() {
            return Err(PidgesError::storage(format!(
                "expected a regular file at {}",
                path.display()
            )));
        }
        let mut bytes = Vec::new();
        file.take(FILE_SIZE_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| PidgesError::io(&format!("cannot read {}", path.display()), error))?;
        if bytes.len() > FILE_SIZE_LIMIT {
            return Err(PidgesError::too_large(format!(
                "{} is larger than the {FILE_SIZE_LIMIT}-byte limit",
                path.display()
            )));
        }
        Ok(Some(bytes))
    }

    fn read_file_text_optional(path: &Path) -> Result<Option<(String, String)>, PidgesError> {
        let Some(bytes) = Self::read_limited(path)? else {
            return Ok(None);
        };
        let revision = sha256_hex(&bytes);
        let text = String::from_utf8(bytes)
            .map_err(|_| PidgesError::yaml(format!("{} is not valid UTF-8", path.display())))?;
        Ok(Some((text, revision)))
    }

    fn file_revision(path: &Path) -> Result<Option<String>, PidgesError> {
        let Some(bytes) = Self::read_limited(path)? else {
            return Ok(None);
        };
        Ok(Some(sha256_hex(&bytes)))
    }

    pub fn post(&self, request: PostRequest) -> Result<PostResult, PidgesError> {
        let (root, destination) = names::parse_stream_path(&request.path)?;
        names::validate_name("sent_by", &request.sent_by)?;
        limits::validate_subject(&request.subject)?;
        let body = request.body.unwrap_or_default();
        limits::validate_body(&body, MESSAGE_BODY_LIMIT)?;
        if let Some(data) = &request.data {
            limits::validate_data(data)?;
        }
        let ttl = time::ttl_duration(request.ttl_hours)?;

        let (sent_at_clock, system_time) = time::sample_now();
        let sent_at = time::format_time(&sent_at_clock);
        let expires_at_clock = sent_at_clock
            + chrono::Duration::from_std(ttl)
                .map_err(|error| PidgesError::invalid_ttl(error.to_string()))?;
        let expires_at = time::format_time(&expires_at_clock);
        let slug = names::slugify(&request.subject);

        for _ in 0..8 {
            let id = {
                let mut generator = self
                    .ulid_generator
                    .lock()
                    .map_err(|_| PidgesError::internal("ULID generator is poisoned"))?;
                generator
                    .generate_from_datetime(system_time)
                    .map_err(|error| {
                        PidgesError::storage(format!("cannot generate a monotonic ULID: {error}"))
                    })?
                    .to_string()
                    .to_ascii_uppercase()
            };
            let filename = format!("{id}-{slug}.md");
            let content = frontmatter::render_message(&MessageDoc {
                id: &id,
                sent_by: &request.sent_by,
                sent_at: &sent_at,
                subject: &request.subject,
                expires_at: &expires_at,
                data: request.data.as_ref(),
                body: &body,
            });
            limits::validate_rendered_document(&content)?;
            let destination_dir = self.ensure_dir(&[root, &destination])?;
            let target = destination_dir.join(&filename);
            match Self::publish_new(&destination_dir, &target, content.as_bytes())? {
                Publish::Published => {
                    return Ok(PostResult {
                        reference: format!("{root}/{destination}/{id}"),
                        id,
                        sent_at,
                        expires_at,
                    })
                }
                Publish::AlreadyExists => continue,
            }
        }

        Err(PidgesError::storage(
            "could not allocate a unique message ID after 8 attempts",
        ))
    }

    pub fn read(&self, request: ReadRequest) -> Result<ReadResult, PidgesError> {
        self.read_internal(request, true)
    }

    fn read_internal(
        &self,
        request: ReadRequest,
        log_errors: bool,
    ) -> Result<ReadResult, PidgesError> {
        let (root, destination) = names::parse_stream_path(&request.path)?;
        let limit = limits::page_limit(request.limit, DEFAULT_READ_LIMIT, MAX_READ_LIMIT)?;
        if request.before.is_some() && request.after.is_some() {
            return Err(PidgesError::invalid_argument(
                "before and after are mutually exclusive",
            ));
        }
        let before = request
            .before
            .as_deref()
            .map(|value| {
                names::canonical_ulid(value)
                    .map_err(|error| PidgesError::invalid_argument(error.message))
            })
            .transpose()?;
        let after = request
            .after
            .as_deref()
            .map(|value| {
                names::canonical_ulid(value)
                    .map_err(|error| PidgesError::invalid_argument(error.message))
            })
            .transpose()?;
        let now = Utc::now();

        let Some(directory) = self.existing_dir(&[root, &destination])? else {
            return Ok(ReadResult {
                messages: Vec::new(),
                next_cursor: None,
            });
        };

        let mut candidates = Self::message_candidates(&directory)?;
        candidates.sort_by(|left, right| right.0.cmp(&left.0));
        if let Some(before) = &before {
            candidates.retain(|(id, _)| id < before);
        }
        if let Some(after) = &after {
            candidates.retain(|(id, _)| id > after);
        }
        if after.is_some() {
            // Catch-up reads return the oldest page so an `after` cursor
            // advances monotonically without skipping messages.
            candidates.reverse();
        }

        let mut messages = Vec::new();
        for (id, path) in candidates {
            match Self::parse_message_file(&path, root, &destination, now) {
                Ok(Some(message)) => {
                    debug_assert_eq!(message.id, id);
                    messages.push(message);
                    if messages.len() > limit {
                        break;
                    }
                }
                Ok(None) => {
                    let _ = remove_if_exists(&path);
                }
                Err(error) => {
                    if log_errors {
                        eprintln!(
                            "pidges: skipping unreadable message {}: {}",
                            path.display(),
                            error.message
                        );
                    }
                }
            }
        }

        let more = messages.len() > limit;
        if more {
            messages.truncate(limit);
        }
        let next_cursor = if more {
            messages.last().map(|message| message.id.clone())
        } else {
            None
        };
        if after.is_some() {
            messages.reverse();
        }

        Ok(ReadResult {
            messages,
            next_cursor,
        })
    }

    /// Validates and normalises a wait request once, before a waiter thread is
    /// spawned.
    pub(crate) fn prepare_wait(request: WaitRequest) -> Result<ValidatedWait, PidgesError> {
        if request.paths.is_empty() || request.paths.len() > MAX_WAIT_PATHS {
            return Err(PidgesError::invalid_argument(format!(
                "paths must contain between 1 and {MAX_WAIT_PATHS} destinations"
            )));
        }
        let mut paths = BTreeSet::new();
        for path in &request.paths {
            let (root, destination) = names::parse_stream_path(path)?;
            paths.insert(format!("{root}/{destination}"));
        }
        let limit = limits::page_limit(request.limit, DEFAULT_READ_LIMIT, MAX_READ_LIMIT)?;
        let timeout = limits::wait_timeout(request.timeout_seconds)?;
        let after = request
            .after
            .as_deref()
            .map(|value| {
                names::canonical_ulid(value)
                    .map_err(|error| PidgesError::invalid_argument(error.message))
            })
            .transpose()?;
        Ok(ValidatedWait {
            paths: paths.into_iter().collect(),
            after,
            limit,
            timeout,
        })
    }

    /// Long-poll one or more streams until a matching message arrives, the
    /// timeout expires, or the caller cancels.
    pub(crate) fn wait(
        &self,
        request: ValidatedWait,
        cancelled: &AtomicBool,
    ) -> Result<WaitResult, PidgesError> {
        let ValidatedWait {
            paths,
            after,
            limit,
            timeout,
        } = request;
        let deadline = Instant::now() + timeout;

        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Ok(WaitResult {
                    messages: Vec::new(),
                    cursor: after,
                    timed_out: false,
                    cancelled: true,
                });
            }

            let mut messages = Vec::new();
            for path in &paths {
                let result = self.read_internal(
                    ReadRequest {
                        path: path.clone(),
                        limit: Some(limit as u64),
                        before: None,
                        after: after.clone(),
                    },
                    false,
                )?;
                messages.extend(result.messages);
            }
            if after.is_some() {
                messages.sort_by(|left, right| left.id.cmp(&right.id));
            } else {
                messages.sort_by(|left, right| right.id.cmp(&left.id));
            }
            messages.truncate(limit);
            if !messages.is_empty() {
                let cursor = messages.iter().map(|message| &message.id).max().cloned();
                if after.is_some() {
                    messages.reverse();
                }
                return Ok(WaitResult {
                    messages,
                    cursor,
                    timed_out: false,
                    cancelled: false,
                });
            }

            let now = Instant::now();
            if now >= deadline {
                return Ok(WaitResult {
                    messages: Vec::new(),
                    cursor: after,
                    timed_out: true,
                    cancelled: false,
                });
            }
            let remaining = deadline.saturating_duration_since(now);
            std::thread::sleep(remaining.min(Duration::from_millis(200)));
        }
    }

    pub fn get(&self, reference: &str) -> Result<Option<Value>, PidgesError> {
        match names::parse_reference(reference)? {
            names::Reference::Stream { root, name, id } => {
                let Some(directory) = self.existing_dir(&[root, &name])? else {
                    return Ok(None);
                };
                let Some(path) = Self::find_message_file(&directory, &id)? else {
                    return Ok(None);
                };
                let Some(message) = Self::parse_message_file(&path, root, &name, Utc::now())?
                else {
                    let _ = remove_if_exists(&path);
                    return Ok(None);
                };
                serde_json::to_value(message)
                    .map(Some)
                    .map_err(|error| PidgesError::internal(error.to_string()))
            }
            names::Reference::Knowledge { name, key } => {
                let Some(directory) = self.existing_dir(&["kb", &name])? else {
                    return Ok(None);
                };
                let Some(path) = Self::locate_kb_file(&directory, &key)? else {
                    return Ok(None);
                };
                Self::parse_knowledge_file(&path, &name, &key)?
                    .map(|entry| {
                        serde_json::to_value(entry)
                            .map_err(|error| PidgesError::internal(error.to_string()))
                    })
                    .transpose()
            }
        }
    }

    pub fn put(&self, request: PutRequest) -> Result<PutResult, PidgesError> {
        let destination = names::parse_kb_path(&request.path)?;
        names::validate_name("knowledge key", &request.key)?;
        names::validate_name("sent_by", &request.sent_by)?;
        limits::validate_subject(&request.subject)?;
        let body = request.body.unwrap_or_default();
        limits::validate_body(&body, KB_BODY_LIMIT)?;
        if let Some(data) = &request.data {
            limits::validate_data(data)?;
        }

        let _lock = self.kb_lock()?;
        if let Some(git) = &self.git {
            git.check_fatal_files()?;
        }
        let directory = match self.existing_dir(&["kb", &destination])? {
            Some(directory) => directory,
            None => self.root.join("kb").join(&destination),
        };
        let target = match Self::locate_kb_file(&directory, &request.key)? {
            Some(path) => path,
            None => directory.join(format!("{}.md", request.key)),
        };
        let current = Self::file_revision(&target)?;

        match &request.expected_revision {
            ExpectedRevision::Any => {}
            ExpectedRevision::CreateOnly => {
                if current.is_some() {
                    return Err(PidgesError::stale_revision(
                        "knowledge entry already exists; expected_revision was null",
                    ));
                }
            }
            ExpectedRevision::Match(expected) => match &current {
                None => {
                    return Err(PidgesError::stale_revision(format!(
                        "knowledge entry does not exist; expected revision {expected} not found"
                    )))
                }
                Some(actual) if actual != expected => {
                    return Err(PidgesError::stale_revision(format!(
                        "knowledge entry has revision {actual}, not {expected}"
                    )))
                }
                Some(_) => {}
            },
        }

        let updated_at_clock = Utc::now();
        let updated_at = time::format_time(&updated_at_clock);
        let content = frontmatter::render_knowledge(&KnowledgeDoc {
            key: &request.key,
            subject: &request.subject,
            updated_by: &request.sent_by,
            updated_at: &updated_at,
            data: request.data.as_ref(),
            body: &body,
        });
        limits::validate_rendered_document(&content)?;
        let revision = sha256_hex(content.as_bytes());
        if let Some(git) = &self.git {
            git.recover_dirty_entries(None)?;
        }
        let directory = self.ensure_dir(&["kb", &destination])?;
        let target = directory.join(format!("{}.md", request.key));
        Self::replace_file(&directory, &target, content.as_bytes())?;
        let relative_path = format!("{destination}/{}.md", request.key);
        if let Some(git) = &self.git {
            git.commit_put(
                &relative_path,
                &request.sent_by,
                &request.subject,
                &updated_at,
            )
            .map_err(|error| {
                PidgesError::git(format!(
                    "knowledge entry was written at revision {revision}, but the Git commit failed: {}",
                    error.message
                ))
            })?;
        }

        Ok(PutResult {
            reference: format!("kb/{destination}/{}", request.key),
            revision,
            updated_at,
        })
    }

    pub fn delete(
        &self,
        reference: &str,
        expected_revision: Option<&str>,
    ) -> Result<DeleteResult, PidgesError> {
        match names::parse_reference(reference)? {
            names::Reference::Stream { root, name, id } => {
                let Some(directory) = self.existing_dir(&[root, &name])? else {
                    return Ok(DeleteResult { deleted: false });
                };
                let Some(path) = Self::find_message_file(&directory, &id)? else {
                    return Ok(DeleteResult { deleted: false });
                };
                let expired = matches!(
                    Self::parse_message_file(&path, root, &name, Utc::now()),
                    Ok(None)
                );
                if expired {
                    let _ = remove_if_exists(&path);
                    return Ok(DeleteResult { deleted: false });
                }
                if let Some(expected) = expected_revision {
                    match Self::file_revision(&path)? {
                        Some(actual) if actual == expected => {}
                        Some(actual) => {
                            return Err(PidgesError::stale_revision(format!(
                                "message has revision {actual}, not {expected}"
                            )))
                        }
                        None => return Ok(DeleteResult { deleted: false }),
                    }
                }
                Ok(DeleteResult {
                    deleted: remove_if_exists(&path)?,
                })
            }
            names::Reference::Knowledge { name, key } => {
                let _lock = self.kb_lock()?;
                if let Some(git) = &self.git {
                    git.check_fatal_files()?;
                }
                let Some(directory) = self.existing_dir(&["kb", &name])? else {
                    return Ok(DeleteResult { deleted: false });
                };
                let Some(target) = Self::locate_kb_file(&directory, &key)? else {
                    return Ok(DeleteResult { deleted: false });
                };
                if let Some(expected) = expected_revision {
                    match Self::file_revision(&target)? {
                        Some(actual) if actual == expected => {}
                        Some(actual) => {
                            return Err(PidgesError::stale_revision(format!(
                                "knowledge entry has revision {actual}, not {expected}"
                            )))
                        }
                        None => return Ok(DeleteResult { deleted: false }),
                    }
                }
                let relative_path = format!("{name}/{key}.md");
                if let Some(git) = &self.git {
                    let exclude = if git.is_tracked(&relative_path)? {
                        None
                    } else {
                        Some(relative_path.as_str())
                    };
                    git.recover_dirty_entries(exclude)?;
                }
                let deleted = remove_if_exists(&target)?;
                if deleted {
                    if let Some(git) = &self.git {
                        git.commit_delete(&relative_path).map_err(|error| {
                            PidgesError::git(format!(
                                "knowledge entry was deleted, but the Git commit failed: {}",
                                error.message
                            ))
                        })?;
                    }
                }
                Ok(DeleteResult { deleted })
            }
        }
    }

    pub fn list(
        &self,
        root: &str,
        name: Option<&str>,
        limit: Option<u64>,
        cursor: Option<&str>,
    ) -> Result<ListResult, PidgesError> {
        let limit = limits::page_limit(limit, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT)?;
        if let Some(cursor) = cursor {
            names::validate_name("cursor", cursor)?;
        }

        let (directory, key_mode) = match root {
            "dm" | "ch" => {
                if name.is_some() {
                    return Err(PidgesError::invalid_argument(
                        "name is only valid when listing kb keys",
                    ));
                }
                let Some(directory) = self.existing_dir(&[root])? else {
                    return Ok(ListResult {
                        entries: Vec::new(),
                        next_cursor: None,
                    });
                };
                (directory, false)
            }
            "kb" => {
                if let Some(name) = name {
                    names::validate_name("knowledge destination name", name)?;
                    let Some(directory) = self.existing_dir(&["kb", name])? else {
                        return Ok(ListResult {
                            entries: Vec::new(),
                            next_cursor: None,
                        });
                    };
                    (directory, true)
                } else {
                    let Some(directory) = self.existing_dir(&["kb"])? else {
                        return Ok(ListResult {
                            entries: Vec::new(),
                            next_cursor: None,
                        });
                    };
                    (directory, false)
                }
            }
            _ => {
                return Err(PidgesError::invalid_argument(
                    "root must be one of dm, ch, or kb",
                ))
            }
        };

        let mut entries = Vec::new();
        let read_dir = match fs::read_dir(&directory) {
            Ok(read_dir) => read_dir,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ListResult {
                    entries: Vec::new(),
                    next_cursor: None,
                })
            }
            Err(error) => {
                return Err(PidgesError::io(
                    &format!("cannot list {}", directory.display()),
                    error,
                ))
            }
        };

        for entry in read_dir {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::io(
                        &format!("cannot list {}", directory.display()),
                        error,
                    ))
                }
            };
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::io(
                        &format!("cannot inspect {}", entry.path().display()),
                        error,
                    ))
                }
            };
            if is_link_like(&metadata) {
                continue;
            }
            let file_type = metadata.file_type();
            let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if file_name.starts_with(".pidges-") && file_name.ends_with(".tmp") {
                remove_if_stale(&entry.path());
                continue;
            }
            if key_mode {
                let Some(key) = file_name.strip_suffix(".md") else {
                    continue;
                };
                if !file_type.is_file() || names::validate_name("knowledge key", key).is_err() {
                    continue;
                }
                entries.push(key.to_string());
            } else {
                if !file_type.is_dir()
                    || names::validate_name("destination name", &file_name).is_err()
                {
                    continue;
                }
                entries.push(file_name);
            }
        }

        entries.sort();
        if let Some(cursor) = cursor {
            entries.retain(|entry| entry.as_str() > cursor);
        }
        let next_cursor = if entries.len() > limit {
            entries.truncate(limit);
            entries.last().cloned()
        } else {
            None
        };
        Ok(ListResult {
            entries,
            next_cursor,
        })
    }

    fn message_candidates(directory: &Path) -> Result<Vec<(String, PathBuf)>, PidgesError> {
        let read_dir = match fs::read_dir(directory) {
            Ok(read_dir) => read_dir,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(PidgesError::io(
                    &format!("cannot list {}", directory.display()),
                    error,
                ))
            }
        };
        let mut candidates = Vec::new();
        for entry in read_dir {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::io(
                        &format!("cannot list {}", directory.display()),
                        error,
                    ))
                }
            };
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::io(
                        &format!("cannot inspect {}", entry.path().display()),
                        error,
                    ))
                }
            };
            if is_link_like(&metadata) || !metadata.is_file() {
                continue;
            }
            let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if file_name.starts_with(".pidges-") && file_name.ends_with(".tmp") {
                remove_if_stale(&entry.path());
                continue;
            }
            if let Some(id) = names::filename_ulid(&file_name) {
                candidates.push((id, entry.path()));
            }
        }
        Ok(candidates)
    }

    fn find_message_file(directory: &Path, id: &str) -> Result<Option<PathBuf>, PidgesError> {
        let read_dir = match fs::read_dir(directory) {
            Ok(read_dir) => read_dir,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(PidgesError::io(
                    &format!("cannot list {}", directory.display()),
                    error,
                ))
            }
        };
        for entry in read_dir {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::io(
                        &format!("cannot list {}", directory.display()),
                        error,
                    ))
                }
            };
            let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if names::filename_ulid(&file_name).as_deref() != Some(id) {
                continue;
            }
            let metadata = match fs::symlink_metadata(entry.path()) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::io(
                        &format!("cannot inspect {}", entry.path().display()),
                        error,
                    ))
                }
            };
            if is_link_like(&metadata) {
                return Err(PidgesError::invalid_path(format!(
                    "symlinks are not allowed in the store: {}",
                    entry.path().display()
                )));
            }
            return Ok(Some(entry.path()));
        }
        Ok(None)
    }

    fn locate_kb_file(directory: &Path, key: &str) -> Result<Option<PathBuf>, PidgesError> {
        let target = format!("{key}.md");
        let read_dir = match fs::read_dir(directory) {
            Ok(read_dir) => read_dir,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(PidgesError::io(
                    &format!("cannot list {}", directory.display()),
                    error,
                ))
            }
        };

        let mut case_collision = None;
        for entry in read_dir {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::io(
                        &format!("cannot list {}", directory.display()),
                        error,
                    ))
                }
            };
            let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if file_name == target {
                let metadata = match fs::symlink_metadata(entry.path()) {
                    Ok(metadata) => metadata,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => {
                        return Err(PidgesError::io(
                            &format!("cannot inspect {}", entry.path().display()),
                            error,
                        ))
                    }
                };
                if is_link_like(&metadata) {
                    return Err(PidgesError::invalid_path(format!(
                        "symlinks are not allowed in the store: {}",
                        entry.path().display()
                    )));
                }
                if !metadata.is_file() {
                    return Err(PidgesError::storage(format!(
                        "expected a regular file at {}",
                        entry.path().display()
                    )));
                }
                return Ok(Some(entry.path()));
            }
            if case_collision.is_none() && file_name.eq_ignore_ascii_case(&target) {
                case_collision = Some(entry.path());
            }
        }
        if let Some(path) = case_collision {
            return Err(PidgesError::storage(format!(
                "case-insensitive filename collision: {} conflicts with {target}; rename it to lower case",
                path.display()
            )));
        }
        Ok(None)
    }

    fn parse_message_file(
        path: &Path,
        root: &str,
        destination: &str,
        now: chrono::DateTime<Utc>,
    ) -> Result<Option<Message>, PidgesError> {
        let filename = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| PidgesError::storage(format!("invalid filename {}", path.display())))?;
        let file_id = names::filename_ulid(filename).ok_or_else(|| {
            PidgesError::storage(format!("not a message filename: {}", path.display()))
        })?;
        let Some((text, revision)) = Self::read_file_text_optional(path)? else {
            return Ok(None);
        };
        let parsed = frontmatter::parse_document(&text)?;
        let mut fields = parsed.fields;
        let id = take_string(&mut fields, "id", path)?;
        if !id.eq_ignore_ascii_case(&file_id) {
            return Err(PidgesError::yaml(format!(
                "{}: front matter id {id:?} does not match filename",
                path.display()
            )));
        }
        let sent_by = take_string(&mut fields, "sent_by", path)?;
        let subject = take_string(&mut fields, "subject", path)?;
        names::validate_name("sent_by", &sent_by)
            .map_err(|error| PidgesError::yaml(format!("{}: {}", path.display(), error.message)))?;
        limits::validate_subject(&subject)
            .map_err(|error| PidgesError::yaml(format!("{}: {}", path.display(), error.message)))?;
        let sent_at_text = take_string(&mut fields, "sent_at", path)?;
        let expires_at_text = take_string(&mut fields, "expires_at", path)?;
        let sent_at = time::parse_time(&sent_at_text)?;
        let expires_at = time::parse_time(&expires_at_text)?;
        let data = take_data(&mut fields, path)?;
        if expires_at <= now {
            return Ok(None);
        }
        limits::validate_body(&parsed.body, MESSAGE_BODY_LIMIT)?;
        Ok(Some(Message {
            reference: format!("{root}/{destination}/{file_id}"),
            id: file_id,
            sent_by,
            sent_at: time::format_time(&sent_at),
            subject,
            body: parsed.body,
            data,
            expires_at: time::format_time(&expires_at),
            revision,
        }))
    }

    fn parse_knowledge_file(
        path: &Path,
        destination: &str,
        key: &str,
    ) -> Result<Option<KnowledgeEntry>, PidgesError> {
        let Some((text, revision)) = Self::read_file_text_optional(path)? else {
            return Ok(None);
        };
        let parsed = frontmatter::parse_document(&text)?;
        let mut fields = parsed.fields;
        let stored_key = take_string(&mut fields, "key", path)?;
        if stored_key != key {
            return Err(PidgesError::yaml(format!(
                "{}: front matter key {stored_key:?} does not match filename",
                path.display()
            )));
        }
        let subject = take_string(&mut fields, "subject", path)?;
        let updated_by = take_string(&mut fields, "updated_by", path)?;
        names::validate_name("updated_by", &updated_by)
            .map_err(|error| PidgesError::yaml(format!("{}: {}", path.display(), error.message)))?;
        limits::validate_subject(&subject)
            .map_err(|error| PidgesError::yaml(format!("{}: {}", path.display(), error.message)))?;
        if fields.remove("expires_at").is_some() {
            return Err(PidgesError::yaml(format!(
                "{}: knowledge entries must not have an expires_at field",
                path.display()
            )));
        }
        let updated_at_text = take_string(&mut fields, "updated_at", path)?;
        let updated_at = time::parse_time(&updated_at_text)?;
        let data = take_data(&mut fields, path)?;
        limits::validate_body(&parsed.body, KB_BODY_LIMIT)?;
        Ok(Some(KnowledgeEntry {
            reference: format!("kb/{destination}/{key}"),
            key: key.to_string(),
            subject,
            updated_by,
            updated_at: time::format_time(&updated_at),
            body: parsed.body,
            data,
            revision,
        }))
    }

    fn publish_new(
        directory: &Path,
        target: &Path,
        content: &[u8],
    ) -> Result<Publish, PidgesError> {
        let temporary = write_temporary(directory, content)?;
        let result = retry_io(|| publish_no_replace(&temporary, target));
        match result {
            Ok(()) => {
                #[cfg(not(windows))]
                let _ = remove_file_retry(&temporary);
                sync_directory(directory);
                Ok(Publish::Published)
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let _ = remove_file_retry(&temporary);
                Ok(Publish::AlreadyExists)
            }
            Err(error) => {
                let _ = remove_file_retry(&temporary);
                Err(PidgesError::storage(format!(
                    "cannot publish {}: {error}",
                    target.display()
                )))
            }
        }
    }

    fn replace_file(directory: &Path, target: &Path, content: &[u8]) -> Result<(), PidgesError> {
        let temporary = write_temporary(directory, content)?;
        if let Err(error) = retry_io(|| fs::rename(&temporary, target)) {
            let _ = remove_file_retry(&temporary);
            return Err(PidgesError::storage(format!(
                "cannot replace {}: {error}",
                target.display()
            )));
        }
        sync_directory(directory);
        Ok(())
    }
}

enum Publish {
    Published,
    AlreadyExists,
}

fn take_string(
    fields: &mut Map<String, Value>,
    key: &str,
    path: &Path,
) -> Result<String, PidgesError> {
    match fields.remove(key) {
        Some(Value::String(value)) => Ok(value),
        Some(_) => Err(PidgesError::yaml(format!(
            "{}: front matter field {key:?} must be a string",
            path.display()
        ))),
        None => Err(PidgesError::yaml(format!(
            "{}: front matter is missing required field {key:?}",
            path.display()
        ))),
    }
}

fn take_data(fields: &mut Map<String, Value>, path: &Path) -> Result<Option<Value>, PidgesError> {
    let Some(value) = fields.remove("data") else {
        return Ok(None);
    };
    limits::validate_data(&value).map_err(|error| {
        PidgesError::yaml(format!(
            "{}: invalid data: {}",
            path.display(),
            error.message
        ))
    })?;
    Ok(Some(value))
}

fn write_temporary(directory: &Path, content: &[u8]) -> Result<PathBuf, PidgesError> {
    for _ in 0..8 {
        let path = directory.join(format!(
            ".pidges-{}-{}.tmp",
            process::id(),
            Ulid::new().to_string().to_ascii_uppercase()
        ));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(content).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = remove_file_retry(&path);
                    return Err(PidgesError::io(
                        &format!("cannot write {}", path.display()),
                        error,
                    ));
                }
                drop(file);
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(PidgesError::io(
                    &format!("cannot create a temporary file in {}", directory.display()),
                    error,
                ))
            }
        }
    }
    Err(PidgesError::storage(
        "could not allocate a temporary filename after 8 attempts",
    ))
}

fn remove_if_exists(path: &Path) -> Result<bool, PidgesError> {
    match retry_io(|| fs::remove_file(path)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(PidgesError::io(
            &format!("cannot delete {}", path.display()),
            error,
        )),
    }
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
                ))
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
            "case-insensitive directory collision: {} conflicts with {component}; rename it to lower case",
            parent.join(name).display()
        )));
    }
    Ok(())
}

/// Removes a temporary file older than one hour.
fn remove_if_stale(path: &Path) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    if !metadata.is_file() || is_link_like(&metadata) {
        return;
    }
    let Ok(modified) = metadata.modified() else {
        return;
    };
    let Ok(age) = SystemTime::now().duration_since(modified) else {
        return;
    };
    if age >= Duration::from_secs(3600) {
        let _ = remove_file_retry(path);
    }
}

fn remove_file_retry(path: &Path) -> std::io::Result<()> {
    match retry_io(|| fs::remove_file(path)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn cleanup_stale_files(directory: &Path, prefix: &str, suffix: &str) {
    let Ok(read_dir) = fs::read_dir(directory) else {
        return;
    };
    for entry in read_dir.flatten() {
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        if file_name.starts_with(prefix) && file_name.ends_with(suffix) {
            remove_if_stale(&entry.path());
        }
    }
}

#[cfg(windows)]
fn publish_no_replace(temporary: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};

    let from: Vec<u16> = temporary
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let to: Vec<u16> = target
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let result = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if result == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn publish_no_replace(temporary: &Path, target: &Path) -> std::io::Result<()> {
    fs::hard_link(temporary, target)
}

#[cfg(windows)]
fn retry_io<T>(mut operation: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let delays = [5u64, 15, 30, 60, 120, 250];
    let mut last_error = None;
    for (index, delay) in delays.iter().enumerate() {
        match operation() {
            Ok(value) => return Ok(value),
            Err(error) if is_transient_windows_error(&error) => {
                last_error = Some(error);
                if index + 1 < delays.len() {
                    std::thread::sleep(Duration::from_millis(*delay));
                }
            }
            Err(error) => return Err(error),
        }
    }
    Err(last_error.expect("at least one retry delay"))
}

#[cfg(not(windows))]
fn retry_io<T>(mut operation: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    operation()
}

#[cfg(windows)]
fn is_transient_windows_error(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::PermissionDenied
        || matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(text, "{byte:02x}");
    }
    text
}

#[cfg(unix)]
fn sync_directory(directory: &Path) {
    if let Ok(file) = File::open(directory) {
        let _ = file.sync_all();
    }
}

#[cfg(not(unix))]
const fn sync_directory(_directory: &Path) {}
