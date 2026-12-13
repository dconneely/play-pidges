# Changelog

All notable changes to `pidges` are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- The project is released under the MIT licence, with the text in `LICENCE`.

### Changed

- Documentation is organised around a specification, decision records, research notes and a ranked
  plan; the README is now an orientation page.
- The minimum supported Rust version is now 1.89, required by the updated `rusqlite`; `dirs`,
  `rusqlite` and `sha2` are updated to their current releases, and the standard library's file lock
  replaces `fs4`.
- The portable skill's Windows setup examples use placeholder paths instead of a machine-specific
  user directory.

### Deprecated

- The project is archived after a real-use trial showed that a shared memory vault had very limited
  value. There will be no further development or releases, and `2.0.0-rc.1` is the last version.

## 2.0.0-rc.1 - 2026-11-29

A clean redesign from a messaging and knowledge-base server into a shared memory vault. There is no
migration path and no existing-user compatibility layer: v2 requires a fresh store.

### Added

- Five-tool memory vault: `remember`, `recall`, `get`, `forget` and `list`.
- Three memory kinds (`fact`, `decision`, `gotcha`) and three statuses (`active`, `superseded`,
  `deprecated`).
- Hierarchical lowercase tags such as `topic/git` and `topic/git/pathspec`, with a requested tag
  matching itself and its descendants. Tag filters use an indexed SQLite `memory_tags` table rather
  than scanning a delimited text column.
- Flat `global`, `repo-<name>` and `topic-<name>` collections, with `global` included by default
  when querying another collection.
- Ranked recall over SQLite FTS5 exact and Porter-stemmed tokens, with hard collection, kind, tag
  and status filters; snippets, citations and a `max_chars` context budget instead of raw bodies.
- All-terms-first multi-word retrieval with any-term fallback, plus a one-second stat-scan cache
  that local mutations invalidate immediately.
- Atomic supersession: the new memory and the superseded predecessor are written in one Git commit,
  with optional compare-and-swap guards on both the new memory and the target.
- Advisory near-duplicate discovery (`similar_entries`) without automatic merging or rejection.
- Conditional staleness: facts and gotchas are flagged after 90 days; decisions do not decay.
- Disposable SQLite FTS5 index outside the Git worktree, with stat-based change detection, rebuilds,
  corrupt-file reporting and `corrupt_count`.
- Canonical Markdown under `<store>/vault`, strict YAML 1.2-compatible front matter, and optional
  JSON-compatible `data`.
- Cross-process mutation lock at `<store>/.vault.lock`, atomic publication, Git recovery of
  uncommitted memory files, and interrupted-state detection.
- Startup import of existing valid memory files.
- New end-to-end tests for the five-tool surface, lifecycle, supersession, ranking, filters,
  scoping, budgets, staleness, corrupt files, pagination, index repair, two-server sharing and Git
  recovery.
- Deterministic benchmark harness in `examples/benchmark.rs` with 200-memory and 40-query fixtures,
  naive and disciplined `rg` baselines, R-Precision and Recall@5 gates, overlap advice, and latency
  checks over 1,000 records.
- Ten concurrent writer and reader processes with clean commits and no SQLite busy failures.
- Portable `pidges` agent skill in `.agents/skills/pidges`, with a detailed setup reference,
  per-agent MCP configuration snippets, a global `AGENTS.md` block and an opt-in Windows installer.

### Changed

- `pidges` is now explicitly a durable memory and data plane; live coordination remains with a
  harness such as Herdr.
- Git is required. The `--no-git` flag and `PIDGES_NO_GIT` environment variable are removed.
- The v1 knowledge base and message store are rejected at startup with a compatibility error.
- The README, server instructions and tool descriptions describe memory-vault use rather than
  messaging.

### Removed

- `post`, `read`, `wait`, `put` and `delete` tools.
- `dm` and `ch` message streams, TTLs, ULIDs, cursors, long-polling, cancellation and presence.
- Message and knowledge-base compatibility paths, along with the v1 lock and storage layout.

### Security

- Memory content is documented as untrusted input; recalled snippets may contain prompt injection.
- `updated_by` is self-asserted and never used for authorisation.
- The store rejects traversal, symlinks, Windows reparse points and case-colliding collection paths.
- The README documents that Git history and the SQLite index retain content and that secrets must
  not be stored.

## 0.1.0 - 2026-11-28

Initial local release. Git-backed history for the `kb` tree is enabled by default. The
knowledge-base lock lives at `<store>/.kb.lock`, outside `kb/`, so the repository working tree does
not contain lock state.

### Added

- Local MCP stdio server, launched by each client with no daemon or external service.
- `post`, `read`, `wait`, `list`, `get`, `put`, and `delete` tools.
- Long-poll `wait` across up to 16 `dm`/`ch` destinations with an optional `after` cursor, bounded
  timeout, cancellation support, `ping` responsiveness while blocked, and monotonic catch-up when a
  burst exceeds the page limit.
- Non-blocking `read` with an `after` cursor in addition to `before` pagination.
- Expiring `dm/<name>` and `ch/<name>` message streams with a 24-hour default TTL, 120-hour maximum,
  non-destructive newest-first reads, and opaque pagination cursors.
- Persistent `kb/<name>` knowledge collections with caller-chosen keys, direct lookup, create,
  replace, delete, and SHA-256 revisions.
- Compare-and-swap `put` via `expected_revision` (omit for unconditional, `null` for create-only, or
  supply a revision), plus revision-guarded deletes.
- Markdown storage with strict YAML 1.2-compatible front matter: JSON-compatible values only,
  duplicate keys and aliases/anchors/tags rejected, non-finite numbers rejected, and ambiguous
  strings and control characters escaped.
- Atomic message publication that never overwrites an existing message: `MoveFileExW` without
  replacement plus write-through on Windows, hard-link publication on Unix.
- Cross-process knowledge-base locking with atomic replacement, crash-safe OS file locks, and an
  in-process mutex.
- Local Git history for `kb`, enabled by default and disabled with `--no-git` or `PIDGES_NO_GIT`.
  Every successful knowledge mutation is committed without remotes or pushes, with sanitised Git
  configuration, parent-repository isolation, initial import of existing knowledge, scoped recovery
  of uncommitted entries, fatal-state detection before mutation, and explicit `git_error` reporting.
- Opportunistic cleanup of expired messages and stale temporary files; empty destination directories
  remain discoverable.
- Path validation for all namespace components, Windows reserved device names, symlinks, and Windows
  reparse points such as junctions.
- Explicit machine-readable tool errors (`invalid_argument`, `invalid_path`, `invalid_name`,
  `invalid_ttl`, `invalid_data`, `too_large`, `stale_revision`, `storage_error`, `git_error`,
  `yaml_error`, `internal_error`) returned as MCP tool errors.
- MCP protocol negotiation for `2024-11-05`, `2025-03-26`, and `2025-06-18`, structured content only
  where the negotiated version supports it, initialisation gating, bounded input frames, and
  protocol-level JSON-RPC errors.
- CLI: `--store`, `PIDGES_STORE`, `--print-store`, and tilde expansion.
- Platform-appropriate default store under the OS local data directory.
- Unit tests for validation, slugs, TTLs, YAML constraints, and numeric boundaries.
- End-to-end MCP stdio tests for all tools, pagination, expiry, revision conflicts, protocol errors,
  restart persistence, large and invalid frames, reparse-point rejection, cleanup races, long-poll
  wakeups, cancellation and ping during a blocked wait, concurrent messages from 20 processes,
  concurrent knowledge-base create races, and concurrent replace/get/delete races.
- Git integration tests for initialisation, existing-knowledge import, commit messages and authors,
  history, recovery of dirty entries, fatal interrupted states, parent-repository isolation,
  inherited `GIT_*` variables, untracked deletes, temporary-file exclusion, the `--no-git` opt-out,
  missing Git startup failure, and concurrent Git-enabled writes.

### Security

- `sent_by` is self-asserted and never used for authorisation.
- The store rejects traversal, symlink escapes, and Windows reparse points.
- Git recovery rejects collection-directory reparse points as well as leaf links.
- The README documents that this is a best-effort shared store, not secure messaging, that shared
  content is untrusted input, and that secrets must not be stored.

### Fixed

- Quote identifier fields so names such as `0`, `true`, `null`, `1e3` and `0x10` round-trip instead
  of being parsed as YAML scalars.
- Escape YAML-forbidden non-characters U+FFFE and U+FFFF.
- Generate monotonic ULIDs within one process so same-millisecond posts keep their order.
- Avoid creating destination directories when a mutation fails validation or a revision check.
- Stage Git paths through NUL pathspec files, avoiding Windows command-line length limits.
- Use explicit Git directories and worktrees instead of parent discovery.
- Reject duplicate in-flight wait request IDs and clean up duplicate-path watches.
- Reject `null` for `delete.expected_revision`, and return `deleted: false` for expired messages.
- Reject case-insensitive destination directory collisions on write.
- Run Git commands from the worktree root so a subdirectory working directory cannot alter
  pathspecs.
- Allow corrupt stream messages to be deleted while still returning `deleted: false` for expired
  ones.
- Release the KB OS lock before the in-process mutex, and remove the final retry sleep.
