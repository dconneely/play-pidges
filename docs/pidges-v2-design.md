# pidges v2 - a shared memory vault for agents

**Status:** Draft for review  
**Date:** 2026-11-29  
**Working name:** `pidges`

## 1. Purpose

`pidges` v2 is a local, MCP-native **shared memory vault** for agents running on one machine. It is
not a messaging service, task orchestrator, document search engine or generic file store.

The vault stores durable, human-readable Markdown memories, commits them to local Git, and provides
ranked, token-budgeted recall. Its value over a shared writable Git folder is not storage: it is
**cross-harness retrieval, lifecycle, provenance, duplicate advice and context packing**.

The design is gated by a benchmark and a two-week dogfood period. If the vault does not clearly beat
both naive `rg` and a disciplined Git folder, it should not ship. That kill switch is part of the
design, not an afterthought.

## 2. Relationship to Herdr

Herdr remains the control plane for live agents: prompting, wake-ups, pane and agent identity,
lifecycle state, approvals and orchestration.

`pidges` owns durable memory across sessions and clients. It must not grow:

- direct messages, channels, inboxes or broadcasts;
- `post`, `read`, `wait`, TTLs, ULIDs or delivery cursors;
- push notifications, presence, registration or liveness;
- process, pane or approval orchestration;
- authority over agent identity;
- task claims, leases or scheduling.

Herdr can wake an agent with a short, content-free hint such as "recall from pidges for
`repo-play-pidges`". It must not inject raw memory text into a prompt by default.

## 3. Why a shared Git folder is not enough

A shared writable Git folder is the baseline. It is excellent at storage, versioning, diff, blame and
arbitrary files. It does not provide:

- **Ranked retrieval.** `rg` finds matching lines; it does not rank by relevance, scope or lifecycle,
  return snippets with citations, or pack results into a context budget.
- **A current-truth view.** Git stores every version, but not which memory is active, superseded or
  deprecated.
- **Lifecycle transitions.** Superseding a fact and marking the old one superseded atomically is a
  vault operation, not a file edit.
- **Overlap advice.** A folder cannot warn that a new memory is a near-duplicate or replacement
  candidate.
- **Cross-harness access.** Sandboxed or non-shell MCP clients cannot necessarily use a shared folder.
- **Consistent writes.** A folder has last-write-wins updates and partial-file risk unless every
  agent follows the same discipline.

The only user for whom this clearly wins is someone running multiple agent harnesses across multiple
repositories over months, accumulating hundreds of cross-repo gotchas and decisions that no single
`AGENTS.md` can hold. For a single agent in a single repository, a plain Git folder plus `rg` is
usually better.

## 4. Alternatives considered

### A. Memory vault plus bounded read-only Markdown doc roots

Index repository docs and ADRs alongside memories. This added Day-1 value in theory, but a red-team
review rejected it for v2.0:

- Git branch switching silently changes which drafts are indexed as memory;
- large README and CHANGELOG files dilute ranked memory recall;
- indexing third-party Markdown creates a cross-repo prompt-injection surface;
- it competes directly with `rg` and IDE search, which also cover source and configuration files;
- heading-chunking heuristics are a maintenance trap.

It remains a possible v2.1 experiment, not part of the MVP.

### B. Durable task, claim and lease board

A transactional backlog with atomic claims, leases and dependencies. Valuable only when several
autonomous workers outlive Herdr panes or run overnight. It needs a different storage model
(high-frequency SQLite state, not Git commits), risks drifting into orchestration, and does not solve
shared memory for normal interactive agents. Keep it separate if the need arises.

### C. Hybrid RAG with embeddings

FTS5 plus vector search would improve paraphrase recall but requires a model runtime or a daemon,
adds 50-500 MB of packaging, slows process startup, and introduces opaque ranking. Engineering
memory is dense with exact identifiers where BM25 is strong. Defer until a benchmark proves lexical
recall misses real queries.

### D. Event-sourced world model or knowledge graph

Typed entities and relationships. LLMs produce inconsistent names and dangling edges; schema cost
and maintenance collapse risk are high for a local team. Rejected as over-engineering.

### E. Plain Git folder

The honest alternative. If every agent has filesystem access, writes are low-contention, and agents
follow consistent Markdown and Git conventions, use a plain folder. It is simpler and more capable
for search, diff and arbitrary files.

### Chosen: five-tool memory MVP

A Markdown + Git memory vault with a disposable SQLite FTS5 index, five tools and a hard empirical
gate. This is the smallest shape that can prove daily value without becoming a generic RAG service.

## 5. How this is better than a plain Git folder

The vault must justify itself on retrieval and lifecycle, not storage. It provides five concrete
guarantees:

1. **Cross-harness retrieval.** One recall call returns ranked, stemmed, scoped snippets with
   citations across every MCP client, without each harness maintaining private memory.
2. **Current truth.** Default recall returns active memories only; superseded and deprecated records
   are hidden without requiring humans to move files into `archive/`.
3. **Atomic supersession.** Replacing a memory marks the old one superseded in the same Git commit,
   rather than relying on every agent to edit two files correctly.
4. **Context packing.** Results are ranked and packed into an explicit character budget, so an agent
   receives a small, cited context rather than raw `rg` output.
5. **Overlap advice.** Creating a memory returns up to three near-duplicate candidates, reducing
   vault pollution without silently rejecting writes.

A head-to-head comparison:

| Concern | Plain Git folder | `pidges` v2 |
|---|---|---|
| Search, arbitrary files, diff, blame | Native and better | Out of scope; use Git/rg |
| Simplicity and startup cost | No server | Extra process, lock and Git subprocesses |
| Performance under many writes | Direct file writes | Serialised and Git-committed per mutation |
| Last-write-wins updates | Yes | Prevented when `expected_revision` is supplied |
| Commit-before-success | Depends on every agent | Guaranteed by the server |
| Partial-write visibility | Depends on every writer | Atomic publication |
| Current-truth lifecycle | Manual file discipline | Enforced status and supersession |
| Ranked, budgeted recall | `rg` lines | BM25 + metadata + snippets |
| Sandboxed/non-shell MCP clients | No access | Supported |
| Multi-harness shared memory | Each harness separate | One vault |
| Live coordination, wake-ups, identity | Herdr's job | Explicitly out of scope |

Decision rule:

- **Plain Git folder wins** if every agent has filesystem access, writes are low-contention and one
  repository dominates.
- **`pidges` wins** when several harnesses need shared, ranked, current-truth memory across
  repositories and sessions.
- **Neither** suits a task queue, event bus or general document search engine.

## 6. MVP scope

The MVP has five tools:

1. `remember`
2. `recall`
3. `get`
4. `forget`
5. `list`

It supports three kinds: `fact`, `decision` and `gotcha`. It uses a disposable SQLite FTS5 index over
canonical Markdown files committed to local Git.

Explicitly deferred:

- Git history tooling and `get(commit=...)`;
- read-only doc-root indexing;
- pinned memories;
- `valid_until` and explicit verification timestamps;
- embeddings;
- task/claim/lease boards;
- knowledge graphs;
- message streams.

## 7. Memory model

A memory is one Markdown document at `<collection>/<key>`:

```markdown
---
key: "git-pathspec-windows"
subject: "Git pathspecs break from worktree subdirectories on Windows"
kind: "gotcha"
status: "active"
tags: ["topic/git", "topic/windows/pathspec"]
sources:
  - "commit:3f2a1b0"
  - "path:src/git.rs"
updated_by: "claude-code"
updated_at: "2026-11-29T09:00:00.000Z"
data:
  os: "windows"
---

Setting `--git-dir` and `--work-tree` without also setting the process working directory to the
worktree root makes Git resolve pathspecs relative to the caller's subdirectory. Run Git with
`current_dir` set to the worktree root.
```

### Fields

- `key`: stable identifier within a collection; no generated ULID.
- `subject`: short human label, at most 256 characters.
- `kind`: `fact`, `decision` or `gotcha`.
- `status`: `active`, `superseded` or `deprecated`. New memories are active.
- `tags`: up to 8 hierarchical lowercase tags, at most 3 levels and 64 characters each, such as
  `topic/git` or `topic/git/pathspec`. A requested tag matches itself and its descendants.
- `sources`: up to 20 strings such as paths, URLs or commits.
- `supersedes`: optional ref to an older memory replaced by this one.
- `superseded_by`: server-generated on the replaced memory.
- `deprecated_reason`: optional reason persisted on soft deprecation, at most 256 characters.
- `data`: optional JSON-compatible structured value, at most 64 KiB and depth 32. Not indexed.
- `updated_by`: self-asserted attribution label.
- `updated_at`: server-generated.
- Body: Markdown content, at most 256 KiB.

Deliberately excluded:

- confidence scores, which LLMs do not calibrate;
- `pinned`, which competes with always-loaded harness rules;
- `valid_until` and `verified_at`, which agents populate unreliably;
- free-form `related` links, which rot;
- entities and graph edges.

### Collections

Flat, portable names:

- `global` for machine-wide preferences, facts and gotchas;
- `repo-<name>` for repository-specific memory;
- `topic-<name>` for cross-repo topics.

No nested path grammar. `recall` includes `global` by default when querying another collection.

### Staleness

One transparent rule:

- `fact` and `gotcha`: stale after 90 days without an update;
- `decision`: does not decay by age.

Staleness is a warning, not a filter. A stale memory still appears in recall with `stale: true`.
Updating the memory refreshes `updated_at`.

## 8. Storage layout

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
    topic-windows/
      sharing-violation-retry.md
```

Canonical truth is the Markdown files plus Git. `.index.sqlite` may be deleted at any time and
rebuilt without data loss.

## 9. MCP tools

### `remember`

Create, update or replace a memory.

```typescript
remember({
  collection: string,
  key: string,
  subject: string,
  kind: "fact" | "decision" | "gotcha",
  body?: string,
  tags?: string[],
  sources?: string[],
  data?: JsonValue,
  updated_by: string,
  expected_revision?: string | null,
  supersedes?: string,
  supersedes_expected_revision?: string
}) -> {
  ref: string,
  revision: string,
  updated_at: string,
  similar_entries?: Array<{
    ref: string,
    subject: string,
    updated_at: string,
    score: number
  }>,
  index_stale: boolean
}
```

Semantics:

- This is a full-document replace. Omitted `body`, `tags`, `sources` and `data` are cleared.
- Omitted `expected_revision` is unconditional, `null` is create-only and a string is
  compare-and-swap.
- A memory with status `superseded` or `deprecated` cannot be updated. Create a new memory or
  supersede an active one.
- `supersedes` targets an active memory in the same or another collection. It cannot target itself
  or a missing record. `supersedes_expected_revision` optionally guards the target revision.
- Supersession writes the new memory and marks the old memory `superseded` with `superseded_by` in
  one Git commit.
- `similar_entries` contains up to three active memories in the same collection with lexical overlap.
  It is advisory; it never silently merges or rejects.
- `index_stale` is true if the canonical write and Git commit succeeded but the index update failed;
  recall repairs it.

### `recall`

Ranked, scoped, token-budgeted memory retrieval.

```typescript
recall({
  query?: string,
  collection?: string,
  include_global?: boolean,   // default true when collection is not "global"
  kinds?: Array<"fact" | "decision" | "gotcha">,
  tags?: string[],            // all listed tags must match; a tag matches its descendants
  status?: "active" | "superseded" | "deprecated",  // default "active"
  max_chars?: number,         // default 4000, max 32000
  limit?: number              // default 10, max 50
}) -> {
  memories: Array<{
    ref: string,
    collection: string,
    key: string,
    kind: string,
    status: string,
    subject: string,
    snippet: string,
    tags: string[],
    sources: string[],
    updated_by: string,
    updated_at: string,
    stale: boolean
  }>,
  total_matches: number,
  corrupt_count: number,
  index_stale: boolean
}
```

- With a query, use BM25 ranking over exact and Porter-stemmed tokens. Try an all-terms match first
  and fall back to any-term ranking only when no memory matches every term.
- Without a query, return scoped active memories ordered by `updated_at` descending. This is the
  "what is current or recent here?" onboarding call.
- Hard-filter collection, kind, tags and status before ranking.
- Return snippets and refs, never unbounded bodies.
- `max_chars` is an approximate context budget.
- Stale memories are flagged, not hidden.

### `get`

```typescript
get({
  collection: string,
  key: string
}) -> MemoryRecord | null
```

Returns the full validated current record, including superseded or deprecated records. No historical
commit lookup in the MVP.

### `forget`

```typescript
forget({
  collection: string,
  key: string,
  mode?: "deprecate" | "delete",  // default "deprecate"
  reason?: string,
  updated_by: string,
  expected_revision?: string
}) -> {
  changed: boolean,
  status: "deprecated" | "deleted" | "not_found",
  revision: string | null,
  index_stale: boolean
}
```

- `deprecate` is the default. It sets status `deprecated`, stores `deprecated_reason` (max 256
  characters) and keeps the record visible to `get` and `list`.
- An already-deprecated record is idempotent; a superseded record is rejected.
- `delete` removes the working-tree file and its SQLite row. Git history retains it.
- Missing entries return `not_found` and are idempotent.
- `expected_revision` guards both modes.

### `list`

```typescript
list({
  collection?: string,
  limit?: number,     // default 50, max 200
  cursor?: string
}) -> {
  collections?: string[],
  entries?: Array<{
    ref: string,
    collection: string,
    key: string,
    subject: string,
    kind: string,
    status: string,
    updated_at: string,
    revision: string
  }>,
  errors?: Array<{ key: string, code: string, message: string }>,
  next_cursor: string | null
}
```

Without `collection`, list collection names, including empty directories. With `collection`, return
entry summaries. Unreadable files are reported in `errors`, not hidden and not fatal to the page.

## 10. Retrieval and index

- SQLite FTS5 is a disposable index, not a source of truth.
- The index lives outside the Git worktree at `<store>/.index.sqlite`, in WAL mode with a busy
  timeout.
- Indexed columns: subject, tags and body, with subject weighted above tags and tags above body.
  Store exact-token and Porter-stemmed forms so identifiers and prose both match.
- Tags are normalised into an indexed `memory_tags(memory_rowid, tag)` table. A tag filter matches
  the exact tag and, by prefix range, its descendants.
- Queries are tokenised and escaped; raw FTS5 operators from callers are not passed through.
- Ranking is BM25 with hard filters. Recency is a tie-breaker; no opaque multi-knob scores.
- `recall` on a clean index must not spawn Git. It compares the index's file-state table
  `(rel_path, byte_len, mtime_nanos)` with a lightweight stat scan of `vault/`. The scan is cached for
  up to one second and invalidated by local mutations; a difference triggers an incremental sync or
  rebuild under the lock.
- Multi-word queries use an all-terms pass first and fall back to any-term ranking only when no memory
  matches every term.
- Rebuild reads Markdown directly and never invokes Git, so recall works while a write-blocking Git
  marker exists.
- A corrupt Markdown file does not abort the index. It is recorded in an index-errors table,
  surfaced through `list`, and counted by `recall.corrupt_count`.
- Deleting or corrupting `.index.sqlite` loses no data and triggers a rebuild.

## 11. Lifecycle, overlap and supersession

- Lifecycle is explicit: `active`, `superseded` or `deprecated`.
- Default recall returns active memories only.
- `supersedes` writes the new memory and marks the old one in one Git commit.
- Under `.vault.lock`, both temporary files are written and flushed before publication. If the
  second publication fails in-process, the first is rolled back best-effort and `storage_error` is
  returned. A hard crash between the two renames can leave uncommitted working-tree files; the next
  mutation recovers and commits them without data loss.
- `supersedes` rejects missing, self and non-active targets.
- Near-duplicate advice is lexical and advisory. No automatic merge or rejection, and no claim of
  semantic conflict detection.

## 12. Concurrency and failure

- One cross-process lock at `<store>/.vault.lock`.
- Mutations validate, write a temporary file, publish atomically, commit Git, then update the index
  while still under the lock.
- A stale revision returns `stale_revision` with no filesystem change.
- If Git commit fails after the file write, return `git_error`; the file remains and the next
  mutation's recovery commits it.
- If the index update fails after a successful Git commit, return success with `index_stale: true`.
  Recall repairs it. The index must never become a second source of truth.
- Concurrent readers use WAL and do not block writers. Concurrent writers are serialised by the
  vault lock.

## 13. Git behaviour

- Git is required. There is no `--no-git` mode.
- The repository is local only; no remote is added or pushed.
- Every successful mutation is committed before success is reported.
- Commit messages:
  - `pidges: remember <collection>/<key> by <updated_by>: <subject>`
  - `pidges: supersede <collection>/<key> by <updated_by>: <subject>`
  - `pidges: deprecate <collection>/<key> by <updated_by>`
  - `pidges: delete <collection>/<key> by <updated_by>`
  - `pidges: recover uncommitted memory changes`
- Startup verifies the repository, rejects v1 layouts (`dm/`, `ch/`, `kb/` or `.kb.lock`), imports
  valid memory files, and fails clearly on interrupted Git states.
- Deleted memories remain in Git history. Do not store secrets.
- `gc.auto=0` during commits; run `git -C <store>/vault gc` manually when needed.

## 14. Security and trust

- Memory content is untrusted input. A recalled snippet may contain prompt-injection text.
- `recall` returns `sources` and `updated_by` so callers can judge provenance; neither is
  authentication.
- Any local client can write or poison the vault. There is no access control.
- Do not store secrets. Git history and the SQLite index retain content.
- The optional Herdr bridge sends only a content-free wake hint, never a memory body.

## 15. Limits and errors

- Collection, key and `updated_by`: name grammar, 64 ASCII characters.
- Subject: 256 characters.
- Body: 256 KiB.
- Tags: maximum 8, each at most 64 characters, up to 3 `/`-separated levels with a 32-character
  component limit. A requested tag matches itself and its descendants.
- Sources: maximum 20, each 512 characters.
- `data`: 64 KiB serialised, depth 32, not indexed.
- File: 512 KiB; front matter: 128 KiB.
- `recall`: `max_chars` default 4000, maximum 32000; `limit` default 10, maximum 50.
- `list`: limit default 50, maximum 200.
- Errors: `invalid_argument`, `invalid_name`, `invalid_path`, `invalid_data`, `too_large`,
  `stale_revision`, `storage_error`, `git_error`, `yaml_error`, `index_error`, `internal_error`.
- JSON `null` is rejected for `forget.expected_revision` and
  `remember.supersedes_expected_revision`; it is not treated as an omitted guard.
- Front matter follows YAML 1.2-compatible rules: all string fields are quoted, duplicate keys,
  anchors, aliases, custom tags and non-finite numbers are rejected, Windows reserved device names
  are refused, and symlinks, reparse points and case-colliding paths are rejected.
- Tool execution failures use MCP `isError: true`; protocol failures use JSON-RPC errors.

## 16. Compatibility and naming

The name `pidges` is retained. This is a clean v2.0.0 redesign with no existing users to migrate.
v2 expects a fresh store and provides no migration command.

- A store containing v1 `dm/`, `ch/`, `kb/` or `.kb.lock` is rejected with a clear compatibility
  error.
- `post`, `read`, `wait`, TTLs and path roots are removed from the tool surface.
- Client instructions, README, skills and examples must be updated together.

## 17. Benchmark gate and acceptance tests

The vault must prove its value before shipping. This is a kill switch, not a marketing exercise.

### Corpus

- 200 realistic memories:
  - 40 active replacement memories plus 40 superseded predecessors (40 pairs);
  - 20 deprecated notes;
  - 100 other active memories: 40 cross-repo gotchas, 30 decisions and 30
    environment/tooling facts;
  - memories distributed across `global` and four `repo-*` collections.
- 40 queries:
  - 10 exact identifiers or error strings;
  - 10 current-truth queries that hit superseded pairs;
  - 10 multi-word conceptual or tag queries;
  - 10 scoped repository-onboarding queries.

### Baselines and pass criteria

Compare with `rg` under the same `max_chars = 4000` budget:

- **Naive rg:** `rg` over the vault, files ranked by match count and path.
  - At least +20 percentage points R-Precision (P@R, cut off at `R = min(5, |expected|)`).
  - 0% superseded or deprecated leakage in default recall.
- **Disciplined folder:** `rg --glob '!archive/**'` with superseded and deprecated notes moved to
  `archive/`.
  - At least +10 percentage points R-Precision and Recall@5.
- Report standard P@5, nDCG@5 and MRR alongside R-Precision and Recall@5 as diagnostics.

Standard P@5 is not the gate because several queries legitimately have fewer than five relevant
memories, especially exact identifier lookups with one answer. Dividing by five would cap the best
possible score below the required delta. R-Precision cuts each ranking at the number of relevant
memories, so it tests ranking quality without padding expected sets.
- **One-shot sufficiency:** at least 85% of queries answered within 2,000 characters without a
  follow-up `get`.
- **Overlap advice:** at least 80% Recall@3 on 40 duplicate/replacement pairs and at most 15%
  false-positive warnings on 40 unrelated writes.
- **Latency:** warm cold start under 50 ms; recall over 1,000 records under 15 ms p95 with zero Git
  spawns; full rebuild under 300 ms.
- **Dogfood:** use the MVP across at least two agent harnesses for 14 days. If it has fewer than
  about 20 genuinely useful memories or recall is not called, stop and keep a plain Git folder.

If any mandatory criterion fails, v2 does not ship.

### Measured outcome

Reference run on Windows, 29 November 2026:

- R-Precision +39.4 pp over naive `rg`, +24.6 pp over the design's disciplined folder and +20.4 pp
  over a stronger collection-scoped folder.
- Recall@5 +17.1 pp over the disciplined folder and +10.4 pp over the scoped folder; leakage 0;
  one-shot 100%; overlap advice 100% Recall@3 with 0% false positives.
- Warm open p95 50 ms, at the limit; cached-burst recall p95 24 ms, cold-cache recall p95 18 ms and
  full rebuild median 334 ms, all above the recall target.

The automated gate therefore fails on cold-cache recall and full rebuild latency, so v2 is not
declared shipped. The 14-day dogfood period is still outstanding.

### Functional tests

- `remember` create, update, full replace, CAS conflicts, data round-trip and supersession.
- Atomic supersede writes both records in one commit and leaves no half-state on in-process failure.
- `recall` ranking, filters, scoped browse, stale warnings, `corrupt_count`, `index_stale` and
  character budget.
- `get` current records including superseded and deprecated; missing returns null.
- `forget` deprecate, delete, reason persistence, idempotency and revision guards.
- `list` summaries, errors for corrupt files and lexical pagination.
- Index rebuild, Git/index divergence, corrupt SQLite, commit failure and recovery.
- FTS5 query escaping for `C++`, `foo-bar`, `a:b`, `NOT` and unbalanced quotes.
- Ten concurrent writers and readers on Windows with no lost commits or `SQLITE_BUSY` failures.
- V1 layouts rejected; symlinks, reparse points, reserved names and case collisions rejected.
- A plain Git folder is documented as the simpler alternative when the benchmark value is absent.

## 18. Open decisions

1. **Exact BM25 weights and stale threshold tuning** should come from the benchmark, not design-time
   guesses.
2. **`history` and `get(commit=...)`** are deferred to v2.1 if the MVP passes; Git remains the
   human audit path in the meantime.
3. **Docs indexing** is deferred; it must be re-evaluated only if users report that an empty vault is
   the reason they do not adopt it.
4. **Embeddings** are deferred until lexical recall misses are demonstrated on real queries.

## 19. Summary

v2 is a five-tool shared memory vault: canonical Markdown plus Git, a disposable SQLite FTS5 index,
ranked and budgeted recall, explicit lifecycle and atomic supersession, and advisory overlap checks.

It is not a message bus, task board, document search engine or knowledge graph. Herdr owns live
coordination; a plain Git folder owns simplicity and unrestricted file access. `pidges` earns its
place only if it clears the benchmark and dogfood gates and becomes part of daily multi-harness
work.

## Appendix A. Deployment modes

### Current: local stdio

`pidges` is spawned by each MCP client and speaks stdio. The canonical store and index are local
files. Another machine cannot connect to that process or read that store unless it has separate
access to the same files.

Pointing a second machine at the store over SMB or NFS is not supported. SQLite WAL, Git index locks,
advisory file locks, rename semantics, mtimes and case handling are not reliable enough across
network filesystems for a shared writable vault.

### Possible: network MCP server

MCP Streamable HTTP would let one `pidges` process serve clients on other machines. The store should
remain on the server's local disk; clients must not share the files directly.

This requires more than a transport flag:

- separate JSON-RPC handling from the stdio loop;
- add Streamable HTTP sessions, SSE responses, origin checks, request limits and concurrency;
- add TLS, authentication, per-agent authorisation and per-collection scopes;
- replace self-asserted `updated_by` with authenticated identity for network writes;
- define retention, audit, backup and redaction policy;
- keep Herdr as the control plane.

A generic stdio-to-HTTP bridge is acceptable only for a trusted private-network experiment. It does
not add authentication, TLS, identity or safe concurrency.

Advantages of a network server:

- one canonical store and index across machines, with no Git sync or merge conflicts;
- remote, CI and ephemeral agents can use the same memory;
- central backup, audit, access control and secret scanning;
- server-side retrieval and ranking improvements without upgrading every client;
- read-only and per-repository access modes.

Costs:

- a much larger security and operational surface;
- a single point of failure;
- data governance and privacy obligations;
- network latency and offline behaviour;
- a poisoned memory can affect every connected agent.

### Deferred: Git sync

A local-first sync mode could push and pull the vault through a Git remote. It preserves offline use
but introduces merge conflicts, divergent indexes and no single current truth. It is deferred until
real cross-machine use demonstrates that a central server is unsuitable.

### Recommendation

Finish the local dogfood gate first. If cross-machine demand becomes real, add read-only Streamable
HTTP first, with the store on local disk, behind TLS and an authenticating reverse proxy. Allow writes
only after per-agent identity and audit are in place.
