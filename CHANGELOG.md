# Changelog

All notable changes to `pidges` are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## 0.1.0 - 2026-11-28

Initial local release. Git-backed history for the `kb` tree is enabled by default. The knowledge-base
lock lives at `<store>/.kb.lock`, outside `kb/`, so the repository working tree does not contain lock
state.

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
  duplicate keys and aliases/anchors/tags rejected, non-finite numbers rejected, and ambiguous strings
  and control characters escaped.
- Atomic message publication that never overwrites an existing message: `MoveFileExW` without
  replacement plus write-through on Windows, hard-link publication on Unix.
- Cross-process knowledge-base locking with atomic replacement, crash-safe OS file locks, and an
  in-process mutex.
- Local Git history for `kb`, enabled by default and disabled with `--no-git` or `PIDGES_NO_GIT`.
  Every successful knowledge mutation is committed without remotes or pushes, with sanitised Git
  configuration, parent-repository isolation, initial import of existing knowledge, scoped recovery of
  uncommitted entries, fatal-state detection before mutation, and explicit `git_error` reporting.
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
  history, recovery of dirty entries, fatal interrupted states, parent-repository isolation, inherited
  `GIT_*` variables, untracked deletes, temporary-file exclusion, the `--no-git` opt-out, missing Git
  startup failure, and concurrent Git-enabled writes.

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
- Run Git commands from the worktree root so a subdirectory working directory cannot alter pathspecs.
- Allow corrupt stream messages to be deleted while still returning `deleted: false` for expired ones.
- Release the KB OS lock before the in-process mutex, and remove the final retry sleep.
