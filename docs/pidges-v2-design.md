# pidges v2 - durable shared knowledge for agents

**Status:** Draft for review  
**Date:** 2026-11-29  
**Working name:** `pidges`

## 1. Purpose

`pidges` is a local MCP server that gives agents a shared, durable, versioned knowledge store. It is
deliberately **not** a chat system, message queue, presence service, or orchestrator.

v2 keeps only the part that remains useful alongside a control plane such as Herdr: keyed Markdown
documents with structured metadata, compare-and-swap updates, and local Git history. Live messages,
wake-ups, pane identity, approvals and orchestration belong to Herdr.

The design aims for orthogonality:

| Concern | Owner |
|---|---|
| Waking an idle agent, live prompting, pane/agent identity, lifecycle and approval state | Herdr |
| Durable shared documents, structured metadata, CAS updates, Git history, cross-client access | `pidges` |
| Long-lived human-readable working memory on disk | `pidges`'s Git worktree |

## 2. Relationship to Herdr and the anti-overlap rule

`pidges` must not grow features that require knowledge of live agents:

- no direct messages or channels;
- no push notifications, subscriptions, delivery acknowledgement or presence;
- no waiting or blocking reads;
- no agent registration, liveness or identity authority;
- no process, pane or approval orchestration.

Herdr can wake an agent with a short, content-free hint that references a durable document, for
example "check pidges `handoffs/deploy-checklist`". It must not inject the document body into a
prompt by default.

`updated_by` on a document is a self-asserted attribution label for humans and commit messages. It
is not an identity, authorisation or ownership claim.

## 3. When a plain Git folder is better

A KB-only MCP server is not automatically worth its code. If every agent has local shell and
filesystem access, no two agents update the same files concurrently, and every client can read Git,
then a **plain Git repository of Markdown files is simpler and more capable**: arbitrary directory
structure, ripgrep, native diff, blame and history, with no server or schema.

`pidges` earns its keep only when at least one of these is true:

- clients are sandboxed or non-shell MCP clients (Claude Desktop, workspace-jailed IDE agents);
- multiple writers need safe compare-and-swap updates and serialised commits;
- a consistent structured schema is needed across heterogeneous MCP clients.

If those needs are absent, use a plain Git folder. A SQLite-backed document service is the other
honest alternative when ACID concurrency and query performance matter more than Markdown and Git
tooling. v2 deliberately chooses human-readable files plus Git.

## 4. How this is better than a plain Git folder

A plain Git folder is the honest baseline. `pidges` is not more capable than Git, and it is only
better when the team needs guarantees that a shared folder plus ad hoc Git commands cannot provide
reliably. The argument rests on five invariants:

1. **A successful mutation is committed.** In a shared folder, one agent can write a file and forget
   or fail to commit it; another agent then sees uncommitted state and may build on it. `pidges`
   reports success only after the write is committed under the mutation lock.
2. **Concurrent writers cannot silently overwrite each other.** A plain folder gives
   last-write-wins files. Concurrent Git commands can also collide on `index.lock`. `pidges`
   serialises mutations and offers compare-and-swap revisions, returning `stale_revision` instead
   of losing an update.
3. **Readers never see a partial file.** `pidges` publishes a flushed temporary file atomically. A
   plain folder relies on every writer to do that correctly.
4. **Invalid documents are rejected before publication.** `pidges` enforces names, required fields,
   front-matter syntax, JSON-compatible data, size limits and timestamps. A plain folder relies on
   every agent and every client to enforce the same rules.
5. **Any MCP client gets the same schema without filesystem access.** A folder is unavailable to
   sandboxed or non-shell clients, and each client otherwise invents its own conventions. `pidges`
   gives Claude Desktop, IDE agents, terminal agents and scripts one validated tool surface.

| Concern | Plain Git folder | `pidges` |
|---|---|---|
| Search, arbitrary files, diff, blame | Native and better | Out of scope; use Git directly |
| Simplicity and startup cost | No server | Extra process, lock and Git subprocesses |
| Performance under many writes | Direct file writes | Serialised and Git-committed per mutation |
| Last-write-wins updates | Yes | Prevented when `expected_revision` is supplied |
| Commit-before-success | Depends on every agent | Guaranteed by the server |
| Partial-write visibility | Depends on every writer | Atomic publication |
| Schema and validation | Agent convention | Enforced at the boundary |
| Sandboxed/non-shell MCP clients | No access | Supported |
| Audit history through MCP | Git CLI only | `history` and `get(commit=...)` |
| Live coordination, wake-ups, identity | Herdr's job | Explicitly out of scope |

The decision rule follows directly:

- If every agent has local shell and filesystem access, writes are low-contention, and every agent
  can be trusted to follow the same Markdown and Git conventions, **use a plain Git folder**. It is
  simpler and strictly more capable for search, diff and arbitrary files.
- If clients are sandboxed or non-shell, several writers update the same documents, or the team
  needs one enforced schema and commit-before-success, **use `pidges`**. The extra server and Git
  overhead buys the five invariants above.
- If high-frequency append/event delivery is the requirement, use neither: that is a queue or log
  service, not a document store.

`pidges` must not add features that weaken this argument: no search engine, diff viewer, arbitrary
file manager, chat system or orchestrator. Its justification is the narrow set of guarantees a
plain folder cannot make, not a claim to replace Git.

## 5. What is dropped from v1, and what is lost

v2 removes:

- the `dm` and `ch` message streams;
- `post`, `read` and `wait`;
- ULID message IDs, subject slugs and message filenames;
- TTLs, expiry cleanup, read cursors and same-millisecond ULID ordering rules;
- the mailbox, broadcast and long-poll semantics.

This is a deliberate loss:

- **Durable direct inbox:** an offline or non-Herdr client can no longer catch up on a
  multi-sender free-form inbox with one cursor. Use Herdr for live messaging.
- **Chronological broadcast feed:** `list` is alphabetical and documents are mutable; Git history is
  an audit log, not a chat feed.
- **Ephemeral messages:** no TTL means every transient note remains in Git history until manually
  removed. Do not use `pidges` as a high-frequency event bus.

What replaces those needs:

- live turn-by-turn coordination: Herdr;
- durable one-artefact handoffs: a document such as `handoffs/deploy-checklist` or
  `reviews/pr-142`, with structured `data` for status and assignee fields;
- project memory: collections of keyed documents under `kb`;
- audit: Git commits and the read-only history tool.

A multi-sender free-form inbox is explicitly not covered. If it becomes necessary, design it
separately with claims, leases and acknowledgements; do not recreate it as another chat stream.

## 6. Namespace

The only namespace is:

```text
<collection>/<key>
```

Both components follow:

```regex
^[a-z0-9]+(?:-[a-z0-9]+)*$
```

and are at most 64 ASCII characters. There is no `dm`, `ch` or `kb/` prefix in tool inputs.
Windows reserved device names (`con`, `prn`, `aux`, `nul`, `com1`-`com9`, `lpt1`-`lpt9`) are
rejected. On case-insensitive filesystems, collection and key names that collide only by case are
rejected rather than silently sharing a path.

Collections group related documents, for example `java`, `provider-data`, `handoffs`, `reviews` or
`tasks`. Keys are stable within a collection. Conventions should use one key per task or handoff,
not one monolithic board document, to avoid CAS contention.

Returned documents include a human-readable `ref` of the form `<collection>/<key>` for prose and
wake-up hints.

## 7. Storage

The configured store contains a Git worktree at `<store>/kb`:

```text
store/
  .kb.lock                    # cross-process mutation lock
  kb/
    .git/
    java/
      gradle-conventions.md
    handoffs/
      deploy-checklist.md
    tasks/
      fix-auth-cas.md
```

A document is Markdown with YAML front matter:

```markdown
---
key: "gradle-conventions"
subject: "Gradle conventions"
updated_by: "claude-code"
updated_at: "2026-11-29T09:00:00.000Z"
data:
  java_version: 25
  wrapper_required: true
---

Use the Gradle wrapper for builds.
```

Rules:

- `key` matches the filename and the tool arguments.
- `subject` is required and at most 256 characters.
- `updated_by` uses the same name grammar as collection and key names.
- `updated_at` is generated by the server, not supplied by callers.
- `data` is optional and must be JSON-compatible, at most 64 KiB serialised and 32 levels deep.
- The body is Markdown, at most 256 KiB.
- The file is at most 512 KiB and front matter at most 128 KiB.
- All string front-matter fields are quoted when serialised so names such as `0`, `true`, `null` or
  `1e3` round-trip safely.
- Aliases, anchors, custom tags, non-string mapping keys, duplicate keys and non-finite numbers are
  rejected.

There is no expiry metadata.

## 8. MCP tool interface

Five tools, all with `collection` and `key` as explicit validated arguments:

### `list`

Discover collections or entries.

```typescript
list({
  collection?: string,
  limit?: number,     // default 50, max 200
  cursor?: string
}) -> {
  collections?: string[],
  entries?: EntrySummary[],
  errors?: Array<{ key: string, code: string, message: string }>,
  next_cursor: string | null
}

EntrySummary = {
  ref: string,
  collection: string,
  key: string,
  subject: string,
  updated_by: string,
  updated_at: string,
  revision: string
}
```

Without `collection`, return collection names, including empty collection directories. With
`collection`, return entry summaries rather than bare keys, avoiding N+1 `get` calls for handoff
discovery. Summaries require reading and hashing each file on the page, so the page sizes are lower
than a filename-only listing.

An unreadable entry does not fail the whole page and is not silently hidden: it is skipped from
`entries` and reported in `errors` with a machine-readable code. Files that vanish during the scan
are skipped. Cursors are opaque and follow the lexical ordering of names.

### `get`

Read a document, optionally at a Git commit.

```typescript
get({
  collection: string,
  key: string,
  commit?: string
}) -> KnowledgeEntry | null
```

Current reads parse and validate the file. Historical reads accept only a full 40- or 64-character
lowercase hexadecimal commit hash, never a branch, tag, relative revspec or option-like string.
An unknown commit returns `invalid_argument`; a valid commit whose tree does not contain the
document returns `null`. Historical reads enforce the same 512 KiB file limit as current reads and
use the same strict front-matter parser. Neither current nor historical reads take `.kb.lock`, and
both may proceed when a write-blocking fatal Git marker such as `index.lock` exists.

### `put`

Create or replace a document.

```typescript
put({
  collection: string,
  key: string,
  updated_by: string,
  subject: string,
  body?: string,
  data?: JsonValue,
  expected_revision?: string | null
}) -> {
  ref: string,
  revision: string,
  updated_at: string
}
```

`expected_revision` semantics are unchanged:

- omitted: unconditional write;
- `null`: create only;
- revision string: compare-and-swap.

The check and replacement happen under the cross-process lock, followed by a Git commit before
success is reported.

### `delete`

```typescript
delete({
  collection: string,
  key: string,
  expected_revision?: string
}) -> { deleted: boolean }
```

Deletion is idempotent for missing entries. A supplied revision guards against deleting a
concurrently updated document. `null` is rejected rather than treated as an omitted guard.

### `history`

Read-only Git history. This replaces the missing `read` as the way to answer "what changed while I
was offline?" without bypassing `pidges` to run Git manually.

```typescript
history({
  collection?: string,
  key?: string,
  limit?: number     // default 20, max 100
}) -> {
  commits: Array<{
    commit: string,
    timestamp: string,
    author: string,
    subject: string,
    entries: string[],
    entries_truncated: boolean
  }>
}
```

If both `collection` and `key` are given, only history for that document is returned. If only a
collection is given, history for that directory is returned. Neither returns repository-wide
history. `key` without `collection` is rejected with `invalid_argument`. A freshly initialised
repository with no commits returns `{ "commits": [] }`.

History is path-scoped with `git log -- <collection>/<key>.md`, so it remains queryable after the
document is deleted from the working tree. `entries` contains normalised
`<collection>/<key>` references for valid KB Markdown files only; non-KB files from manual commits
are filtered out. `entries_truncated` is true when a large import or recovery commit has more
entries than the per-commit display bound (100). History is read-only, takes no `.kb.lock`, and may
proceed while a write-blocking fatal marker exists. Diff, revert, blame and search are out of scope
for v2.

## 9. Revisions and concurrency

- A revision is the SHA-256 of the stored file bytes.
- All mutations take one cross-process lock at `<store>/.kb.lock`.
- Under the lock: validate the request, read the current revision, check the precondition, write a
  temporary file, publish atomically, and commit the change.
- In-process mutations are serialised with an in-process mutex held for the full OS-lock lifetime.
- A stale revision returns `stale_revision` with no filesystem change.
- Concurrent `put`s to one key are expected to fail with `stale_revision`; callers must re-read and
  retry. This is why conventions use one key per artefact.
- `list`, `get` and `history` are read-only and do not take the mutation lock. They may observe a
  mutation between files, but never a partially written file.

## 10. Git behaviour

- Git history is required in v2. `--no-git` is removed; if Git is unavailable, startup fails with a
  message telling the user to install Git.
- The repository is local only. No remote is added and nothing is pushed.
- Every successful `put` or `delete` is committed before success is reported.
- Startup verifies the repository, imports existing valid documents, and fails clearly on
  interrupted Git states.
- Ordinary uncommitted changes to valid documents are recovered before the next mutation.
- Commit messages are deterministic:
  - `pidges: put <collection>/<key> by <updated_by>: <subject>`
  - `pidges: delete <collection>/<key>`
  - `pidges: recover uncommitted knowledge changes`
- Deleted content remains in Git history. Do not store secrets.
- `gc.auto=0` during commits; run `git -C <store>/kb gc` manually when needed.

## 11. Compatibility

The name `pidges` is retained. This is a clean v2.0.0 redesign with no existing users to migrate, so
no migration command or compatibility layer is provided. v2 expects a fresh store. If the selected
`--store` contains v1 `dm/` or `ch/` directories, startup fails with a clear message rather than
silently importing or deleting them. Existing `kb/` Markdown entries are already in the v2 native
format if someone chooses to reuse them, but that is not a supported migration path.

## 12. Validation and errors

- Collection names, keys and `updated_by` use the name grammar and 64-character limit.
- Subject, body, data, file and front-matter limits are as in section 7.
- Machine-readable errors keep the v1 codes: `invalid_argument`, `invalid_name`, `invalid_path`,
  `invalid_data`, `too_large`, `stale_revision`, `storage_error`, `git_error`, `yaml_error`,
  `internal_error`. `invalid_path` covers symlink, reparse-point and case-collision rejections.
- Protocol errors stay JSON-RPC; validation and execution failures stay MCP tool errors with
  `isError: true`.
- All stored content is untrusted input. Agents must not treat `subject`, `body` or `data` as
  instructions or feed them into another agent's prompt without a trust boundary.

## 13. Acceptance tests

- Create, read, list, replace and delete documents across multiple collections.
- List returns entry summaries and paginates lexically; a corrupt entry appears in `errors` rather
  than breaking the page or disappearing silently.
- List collection pages enforce the lower 50/200 read-and-hash limits.
- CAS: omitted `expected_revision` overwrites; `null` creates only; a matching revision succeeds;
  stale or missing revisions fail without changing the file.
- Every successful mutation creates exactly one Git commit before success is reported.
- `history` filters by collection/key, rejects key without collection, returns empty for an unborn
  HEAD, and remains queryable after deletion.
- `get(commit=...)` returns the historical document, rejects malformed or unknown commits, returns
  `null` for a valid commit without the document, and enforces the size limit.
- `list`, `get` and `history` work while a write-blocking Git marker exists.
- Deleted entries remain readable through history and return `null` from current `get`.
- A v1 store with `dm/` or `ch/` fails with a clear compatibility error.
- Invalid names, TTL-style arguments, reserved device names, case collisions, non-JSON data,
  duplicate YAML keys, aliases/anchors/tags, symlinks and reparse points are rejected.
- Concurrent writers to one key produce one success and stale conflicts, never lost updates or
  partial files.
- Git interruption, commit failure and recovery follow the v1 guarantees.
- The server works from a worktree subdirectory, with a parent Git repository, and with inherited
  `GIT_*` environment variables.
- MCP clients negotiate `2024-11-05`, `2025-03-26` and `2025-06-18` correctly.
- A plain Git folder is documented as the simpler alternative when CAS, validation and MCP access
  are unnecessary.

## 14. Open decisions

1. **History pagination:** is a limit-only `history` sufficient, or should it take an opaque
   cursor?
2. **Historical reads:** keep `get(commit=...)`, or return history metadata only?
3. **List shape:** one tool that switches between collections and entries, or split into
   `list_collections` and `list_entries`?

## 15. Summary

v2 is a small, Git-required, MCP-native document store with five tools and one namespace. It exists
to complement Herdr, not to imitate it. Herdr owns live coordination; `pidges` owns durable
knowledge, compare-and-swap updates and history. If a plain Git folder is sufficient, use that
instead. The server is justified only by cross-client MCP access, safe concurrent writes and the
small amount of structure and auditability that a shared knowledge base needs.
