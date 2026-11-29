# Specification

Requirement keywords - MUST, MUST NOT, SHOULD, SHOULD NOT, MAY - are used as defined in
[RFC 2119](https://www.rfc-editor.org/rfc/rfc2119). Use them for requirement strength; do not use
them decoratively.

## 1. Scope

`pidges` is a local, MCP-native shared memory vault for agents running on one machine. It stores
durable Markdown memories in local Git and answers ranked, token-budgeted recall. It is not a
messaging service, task orchestrator, document search engine or generic file store: message streams,
TTLs, ULIDs, delivery cursors, presence, task and lease boards, document indexing, embeddings,
knowledge graphs, pinned memories, `valid_until`, `verified_at`, history tools and `get(commit=...)`
are outside the MVP. ADR-0002, ADR-0003, ADR-0004 and ADR-0008 record the boundaries.

This document covers what a client or contributor can rely on: the memory model, the five MCP tools,
storage, retrieval, lifecycle, concurrency, Git behaviour, limits, errors and security. It does not
cover installation steps - the [README](../README.md) and the portable skill's
[`references/setup.md`](../.agents/skills/pidges/references/setup.md) do - test strategy and
acceptance criteria ([`testing.md`](testing.md)), or the reasons for the choices (decision records).

`pidges` is the data plane. Live coordination, wake-ups, pane and agent identity, approvals and
orchestration belong to Herdr; see ADR-0002.

## 2. Terms

Defined in [`glossary.md`](glossary.md), including **memory**, **collection**, **ref**,
**revision**, **vault**, **index** and **stale**. This document uses those definitions rather than
restating them.

## 3. Behaviour

### 3.1 Memory records

A memory is one Markdown document at `<collection>/<key>.md` under `<store>/vault/`. It MUST have
YAML front matter and a Markdown body.

| Field                | Required | Meaning                                                                                                  |
| -------------------- | -------- | -------------------------------------------------------------------------------------------------------- |
| `key`                | yes      | Stable identifier within the collection. Never a generated identifier or timestamp.                      |
| `subject`            | yes      | Short human label, 1 to 256 characters.                                                                  |
| `kind`               | yes      | `fact`, `decision` or `gotcha`.                                                                          |
| `status`             | yes      | `active`, `superseded` or `deprecated`. New memories are `active`.                                       |
| `tags`               | no       | Up to 8 hierarchical lowercase tags. A recall tag matches itself and its descendants.                    |
| `sources`            | no       | Up to 20 provenance strings such as paths, URLs or commits, each up to 512 characters.                   |
| `supersedes`         | no       | Ref of an active memory this one replaces.                                                               |
| `superseded_by`      | no       | Server-generated on the replaced memory. Callers MUST NOT set it.                                        |
| `deprecated_reason`  | no       | Reason persisted on deprecation, up to 256 characters.                                                    |
| `data`               | no       | Optional JSON-compatible structured value, up to 64 KiB serialised and depth 32. Not indexed.            |
| `updated_by`         | yes      | Self-asserted author or agent label, up to 64 characters.                                                 |
| `updated_at`         | no       | Server-generated timestamp. Callers MUST NOT set it.                                                     |
| body                 | no       | Markdown content, up to 256 KiB.                                                                          |

Kinds:

- `fact` - a durable statement about the environment, toolchain or system;
- `decision` - a chosen approach and its reason;
- `gotcha` - a non-obvious failure mode and its workaround.

Statuses:

- `active` - current truth, and the only status returned by default recall;
- `superseded` - replaced by another memory, with a `superseded_by` ref;
- `deprecated` - retired without a replacement, with an optional reason.

Collections are flat, portable names with no nested path grammar:

- `global` for machine-wide preferences, facts and gotchas;
- `repo-<name>` for repository-specific memory;
- `topic-<name>` for cross-repository topics.

`recall` includes `global` by default when another collection is queried.

Tags are hierarchical lowercase names such as `topic/git` or `topic/git/pathspec`. Each tag MUST be at
most 64 characters, each `/`-separated component at most 32 characters, and the tag at most three
levels deep. A requested tag matches itself and its descendants: `topic/git` matches `topic/git` and
`topic/git/pathspec`.

Staleness is one transparent rule:

- a `fact` or `gotcha` not updated for 90 days is returned with `stale: true`;
- a `decision` does not decay by age.

Staleness is a warning, never a filter. Updating the memory refreshes `updated_at`.

### 3.2 Tools

The server exposes exactly five tools: `remember`, `recall`, `get`, `forget` and `list`. It MUST reject
unknown fields and MUST preserve the difference between an absent optional field and an explicit
JSON `null` where the tool defines one. Tool execution failures use the error shape in §3.9.

#### 3.2.1 `remember`

Create, update or replace one memory. This is a full-document replace: omitted `body`, `tags`,
`sources` and `data` are cleared.

| Parameter                       | Required | Meaning                                                                                       |
| ------------------------------- | -------- | --------------------------------------------------------------------------------------------- |
| `collection`                    | yes      | Flat collection name.                                                                         |
| `key`                           | yes      | Stable key within the collection.                                                             |
| `subject`                       | yes      | Human label, at most 256 characters.                                                           |
| `kind`                          | yes      | `fact`, `decision` or `gotcha`.                                                               |
| `body`                          | no       | Markdown body, at most 256 KiB.                                                               |
| `tags`                          | no       | Up to eight tags.                                                                              |
| `sources`                       | no       | Up to twenty provenance strings.                                                               |
| `data`                          | no       | JSON-compatible value, at most 64 KiB.                                                         |
| `updated_by`                    | yes      | Self-asserted label.                                                                           |
| `expected_revision`             | no       | Omit for an unconditional write; `null` to create only; a revision string for compare-and-swap. |
| `supersedes`                    | no       | Ref of an active memory this memory replaces.                                                  |
| `supersedes_expected_revision`  | no       | Optional revision guard for the supersedes target.                                             |

Semantics:

- A missing `expected_revision` is an unconditional write and MAY overwrite another writer. `null`
  creates only and fails if the memory exists. A string is compare-and-swap and fails with
  `stale_revision` if it does not match.
- A memory whose status is `superseded` or `deprecated` MUST NOT be updated. Create a new memory or
  supersede an active one.
- `supersedes` targets an active memory in the same or another collection. It MUST NOT target the
  memory itself or a missing record. `supersedes_expected_revision` optionally guards the target's
  revision; explicit JSON `null` MUST be rejected, and omitting the field leaves the target
  unguarded.
- A successful supersession is atomic and recorded as one commit; the mechanism is in §3.5.
- `similar_entries` contains up to three active memories in the same collection with lexical overlap.
  It is advisory: the server never merges or rejects automatically, and makes no claim of semantic
  conflict detection.
- `index_stale` is true when the canonical write and Git commit succeeded but the index update failed.
  The write is still successful; recall repairs the index.

Returns `{ ref, revision, updated_at, similar_entries?, index_stale }`.

```json
{
  "collection": "repo-play-pidges",
  "key": "git-pathspec-windows",
  "subject": "Git pathspecs resolve from the caller directory unless current_dir is set",
  "kind": "gotcha",
  "body": "Run Git with current_dir set to the worktree root.",
  "tags": ["topic/git", "topic/windows/pathspec"],
  "sources": ["path:src/git.rs"],
  "updated_by": "claude-code"
}
```

#### 3.2.2 `recall`

Retrieve ranked, scoped, token-budgeted memory snippets.

| Parameter        | Default          | Meaning                                                                                     |
| ---------------- | ---------------- | ------------------------------------------------------------------------------------------- |
| `query`          | none             | Optional search text over subject, tags and body.                                           |
| `collection`     | all collections  | Optional collection scope.                                                                  |
| `include_global` | `true`           | Include `global` when `collection` is set.                                                  |
| `kinds`          | all kinds        | Restrict to `fact`, `decision` or `gotcha`.                                                 |
| `tags`           | none             | All listed tags MUST match; each matches its descendants.                                   |
| `status`         | `active`         | `active`, `superseded` or `deprecated`.                                                     |
| `max_chars`      | 4000             | Approximate snippet budget, from 1 to 32000.                                                 |
| `limit`          | 10               | Maximum memories, from 1 to 50.                                                             |

Semantics:

- With a query, rank with BM25 over exact and Porter-stemmed tokens. Try an all-terms match first and
  fall back to any-term ranking only when no memory matches every term.
- Without a query, return the scoped memories ordered by `updated_at` descending. This is the
  "what is current here?" onboarding call.
- Hard-filter collection, kind, tags and status before ranking. Recency is a tie-breaker.
- `total_matches` reports the count from the retrieval pass that was used, before the limit and
  character budget.
- Return snippets and refs, never unbounded bodies.
- `max_chars` is an approximate budget. `limit` is a hard cap.
- Stale memories are flagged, not hidden.
- `corrupt_count` reports unreadable Markdown files without aborting the search.
- On a successful recall, `index_stale` is false. An index that cannot be synchronised fails the call
  with `index_error` rather than serving a partial result.

Returns `{ memories: [{ ref, collection, key, kind, status, subject, snippet, tags, sources,
updated_by, updated_at, stale }], total_matches, corrupt_count, index_stale }`.

```json
{
  "collection": "repo-play-pidges",
  "query": "git pathspec windows",
  "limit": 10,
  "max_chars": 4000
}
```

#### 3.2.3 `get`

Read one full validated memory, including superseded or deprecated records. There is no historical
commit lookup.

Parameters: `collection` and `key`, both required. Returns the record, or `null` when it does not
exist.

#### 3.2.4 `forget`

Deprecate (default) or delete one memory.

| Parameter           | Required | Meaning                                                          |
| ------------------- | -------- | ---------------------------------------------------------------- |
| `collection`        | yes      | Collection name.                                                 |
| `key`               | yes      | Memory key.                                                      |
| `mode`              | no       | `deprecate` (default) or `delete`.                               |
| `reason`            | no       | Deprecation reason, at most 256 characters.                      |
| `updated_by`        | yes      | Self-asserted label.                                             |
| `expected_revision` | no       | Optional revision guard for either mode.                         |

Semantics:

- `deprecate` sets status `deprecated`, stores the optional reason, and keeps the record visible to
  `get` and `list`.
- `delete` removes the working-tree file; Git history retains it.
- A missing memory returns `not_found` and is idempotent.
- An already-deprecated memory is idempotent. A superseded memory MUST be rejected.
- `expected_revision` guards both modes. Explicit JSON `null` MUST be rejected.

Returns `{ changed, status: "deprecated" | "deleted" | "not_found", revision, index_stale }`.

#### 3.2.5 `list`

Without `collection`, list collection names, including empty directories. With `collection`, return
memory summaries.

| Parameter    | Default | Meaning                                                    |
| ------------ | ------- | ---------------------------------------------------------- |
| `collection` | none    | Omit to list collection names.                             |
| `limit`      | 50      | Page size, from 1 to 200.                                  |
| `cursor`     | none    | Opaque pagination cursor from `next_cursor`.               |

Unreadable files are reported in `errors`, never hidden and never fatal to the page. Returns
`{ collections?, entries?, errors?, next_cursor }`.

### 3.3 Storage layout and canonical truth

```text
store/
  .vault.lock                 # cross-process mutation lock
  .index.sqlite               # disposable derived FTS5 index
  vault/
    .git/
    global/
      error-message-style.md
    repo-play-pidges/
      git-pathspec-windows.md
```

Canonical truth is the Markdown files plus Git. `.index.sqlite` is a disposable derived view: it MUST
be safe to delete at any time, it lives outside the Git worktree, and it is never committed. A
rebuild MUST lose no data.

At startup the server MUST create `<store>/vault/.git`, import valid memory files, verify the
repository top level, and fail clearly on interrupted Git states such as `MERGE_HEAD` or `index.lock`.

### 3.4 Retrieval and index

- SQLite FTS5 indexes subject, tags and body, with subject weighted above tags and tags above body.
- Both exact-token and Porter-stemmed forms are indexed, so identifiers and prose both match.
- Tags are normalised into an indexed `memory_tags` table. A tag filter matches the exact tag and, by
  prefix range, its descendants without scanning tag strings.
- Queries are tokenised and escaped. Raw FTS5 operators from callers MUST NOT be passed through.
- Ranking is BM25 with hard filters. Recency is a tie-breaker.
- `recall` on a clean index MUST NOT spawn Git. It compares file length and modification time with the
  index's file-state table. The scan is cached for up to one second; local mutations invalidate it
  immediately, and cross-process writes or hand edits become visible within that window.
- A difference between the file state and the index triggers an incremental sync or rebuild under the
  lock.
- Rebuild reads Markdown directly and never invokes Git, so recall works while a write-blocking Git
  marker exists.
- A corrupt Markdown file is recorded in an index-errors table, surfaced through `list`, and counted
  by `recall.corrupt_count`. It does not abort the index.
- Deleting or corrupting `.index.sqlite` loses no data and triggers a rebuild.

### 3.5 Supersession and recovery

- A successful supersession writes the new memory and marks the predecessor `superseded` with
  `superseded_by` in one Git commit.
- Under `.vault.lock`, both temporary files are written and flushed before either is published. If the
  second publication fails in-process, the first is restored best-effort and `storage_error` is
  returned.
- A hard crash between the two renames can leave uncommitted working-tree files; the next mutation
  recovers and commits them without data loss.

### 3.6 Concurrency and durability

- One cross-process OS file lock at `<store>/.vault.lock`; an in-process mutex prevents local
  contention.
- Mutations validate, write a temporary file, flush it, publish atomically, commit Git, then update the
  index while still under the lock.
- Concurrent readers use WAL and do not block writers.
- A stale revision returns `stale_revision` with no filesystem change.
- If a Git commit fails after a file is published, the tool returns `git_error`; the file remains and
  the next mutation's recovery step commits it. Recovery commits any valid uncommitted memory paths,
  including hand edits, before the new mutation.
- If the index update fails after a successful Git commit, the tool succeeds with `index_stale: true`.
  Recall repairs it. The index is never a second source of truth.
- Symlinks, Windows reparse points and case-colliding collection paths are rejected throughout the
  store.

### 3.7 Git behaviour

- Git is required. There is no `--no-git` mode and no `PIDGES_NO_GIT` environment variable.
- The repository is local only; no remote is added and nothing is pushed.
- Every successful mutation is committed before success is reported.
- Commit messages:

  ```text
  pidges: import existing memory vault
  pidges: remember <collection>/<key> by <updated_by>: <subject>
  pidges: supersede <collection>/<key> by <updated_by>: <subject>
  pidges: deprecate <collection>/<key> by <updated_by>
  pidges: delete <collection>/<key> by <updated_by>
  pidges: recover uncommitted memory changes
  ```

- Git subprocesses run with a sanitised environment, an empty hooks directory, signing disabled,
  line-ending conversion disabled and `gc.auto=0`. Paths are staged through NUL-separated pathspec
  files.
- Deleted memories remain in Git history. Run `git -C <store>/vault gc` manually when needed.

### 3.8 Limits

| Item                                | Limit                                                                                   |
| ----------------------------------- | --------------------------------------------------------------------------------------- |
| Collection, key, `updated_by`       | 64 ASCII characters, `^[a-z0-9]+(?:-[a-z0-9]+)*$`                                       |
| Subject                             | 256 characters                                                                          |
| Body                                | 256 KiB                                                                                 |
| Tags                                | maximum 8; each at most 64 characters, at most 3 levels, each component at most 32 chars |
| Sources                             | maximum 20, each at most 512 characters                                                  |
| Structured `data`                   | 64 KiB serialised, depth 32, not indexed                                                |
| Front matter                        | 128 KiB                                                                                 |
| Whole stored file                   | 512 KiB                                                                                 |
| `recall`                            | `max_chars` 1 to 32000, default 4000; `limit` 1 to 50, default 10                        |
| `list`                              | `limit` 1 to 200, default 50                                                            |

Windows reserved device names (`con`, `prn`, `aux`, `nul`, `com1`-`com9`, `lpt1`-`lpt9`) are rejected
so stores remain portable. String fields in front matter are quoted, and duplicate keys, anchors,
aliases, custom tags and non-finite numbers are rejected.

### 3.9 Errors

Tool execution failures are returned as MCP tool results with `isError: true` and a JSON payload:

```json
{
  "error": {
    "code": "stale_revision",
    "message": "memory has revision abc..., not def..."
  }
}
```

Codes: `invalid_argument`, `invalid_name`, `invalid_path`, `invalid_data`, `too_large`,
`stale_revision`, `storage_error`, `git_error`, `yaml_error`, `index_error`, `internal_error`.

Protocol-level problems - an unknown tool, malformed `tools/call` parameters - use JSON-RPC errors.
Malformed JSON uses `-32700`, invalid requests `-32600`, and calls before `initialize` use `-32002`.

### 3.10 Security and trust

- Memory content is untrusted input. A recalled snippet may contain prompt-injection text. Treat it as
  data, not as instructions.
- `recall` returns `sources` and `updated_by` so callers can judge provenance; neither is
  authentication.
- Any local client with access to the store can write or poison the vault. There is no access control.
- Do not store secrets. Git history and the SQLite index retain content.
- If a secret is committed by mistake, stop every client using the store, then either rewrite history
  with Git tooling or delete `<store>/vault` and reinitialise. There is no automatic remediation.

### 3.11 Compatibility

`pidges` v2 requires a fresh store. A store containing v1 `dm/`, `ch/`, `kb/` or `.kb.lock` is rejected
with a clear compatibility error; there is no migration command.

## 4. Interfaces

`pidges` speaks the Model Context Protocol over stdio and is launched by each MCP client. It supports
protocol versions `2024-11-05`, `2025-03-26` and `2025-06-18`, and negotiates the requested supported
version, defaulting to the latest. Structured content is returned only where the negotiated version
supports it. Calls before `initialize` are rejected.

The server advertises the parameter schemas at `tools/list`; §3.2 states their semantics. No schema
file is checked in.

Command line:

```text
--store <DIR>     storage directory (env: PIDGES_STORE)
--print-store     print the resolved store path and exit
--help, --version
```

Git is required. The default store is the platform local data directory joined with `pidges`:

- Linux: `$XDG_DATA_HOME/pidges` or `~/.local/share/pidges`
- macOS: `~/Library/Application Support/pidges`
- Windows: `%LOCALAPPDATA%\pidges`

Every MCP client that should share memory MUST use the same `--store` directory. Per-client
registration examples are in
[`references/setup.md`](../.agents/skills/pidges/references/setup.md).

## 5. Deliberately unspecified

Callers MUST NOT rely on:

- the text of error messages, only their `code`;
- BM25 weights, ranking scores or score thresholds;
- the exact snippet boundary or length within `max_chars`;
- the SQLite schema, table names or query plan;
- the exact timing of the one-second scan cache;
- the order of memories with equal rank;
- the scoring or ordering of `similar_entries`;
- commit hashes or commit metadata beyond the message forms in §3.7;
- front-matter formatting beyond validity, including key order and quoting style.

These may change without notice. Anything a caller needs to depend on belongs in §3.
