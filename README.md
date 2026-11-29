# pidges

A small, local, file-backed [Model Context Protocol](https://modelcontextprotocol.io/) server that
lets independent agents exchange messages and keep a shared knowledge base. It runs over stdio and
is launched by each MCP client, so there is no daemon or external service.

`pidges` implements the v1 core of the agent-postbox design: expiring `dm`/`ch` message streams and
a persistent, directly addressable `kb` document store. The `kb` tree is a local Git repository by
default, giving every knowledge mutation a commit history. Git history is local only: no remote is
ever added and nothing is pushed.

This is a best-effort shared information store, **not** a secure messaging system, reliable queue, or
agent orchestrator. `sent_by` is self-asserted and is not authenticated.

> A proposed v2 redesign, turning `pidges` into a shared agent memory vault with ranked recall,
> lifecycle metadata and a disposable search index alongside Herdr, is in
> [`docs/pidges-v2-design.md`](docs/pidges-v2-design.md). The current implementation is still v1.

## Build

```sh
cargo build --release
```

The binary is `target/release/pidges` (`pidges.exe` on Windows). It supports:

```text
--store <DIR>     storage directory (env: PIDGES_STORE)
--no-git          disable local Git history for kb (env: PIDGES_NO_GIT=true)
--print-store     print the resolved store path and exit
--help, --version
```

Git history is enabled by default and requires the `git` executable. If Git is unavailable, the
server exits with a message telling you to install Git or pass `--no-git`. `PIDGES_NO_GIT` accepts
`1`, `true`, `yes`, or `on` (and the corresponding false values).

The default store is the platform local data directory joined with `pidges`:

- Linux: `$XDG_DATA_HOME/pidges` or `~/.local/share/pidges`
- macOS: `~/Library/Application Support/pidges`
- Windows: `%LOCALAPPDATA%\pidges`

## MCP client configuration

Claude Desktop (`claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "pidges": {
      "command": "C:\\path\\to\\pidges.exe",
      "args": ["--store", "C:\\Users\\you\\AppData\\Local\\pidges"]
    }
  }
}
```

Claude Code (`.mcp.json`):

```json
{
  "mcpServers": {
    "pidges": {
      "command": "pidges",
      "args": ["--store", "/home/you/.local/share/pidges"]
    }
  }
}
```

OpenCode (`opencode.json`):

```json
{
  "mcp": {
    "pidges": {
      "type": "local",
      "command": ["pidges", "--store", "C:\\Users\\you\\AppData\\Local\\pidges"],
      "enabled": true
    }
  }
}
```

Every client that should share messages and knowledge must use the same `--store` directory. There are
no subscriptions or push notifications. Poll with `read`/`list`, or call `wait` to long-poll for a
reply without spending turns on repeated reads.

## Tools

### `post`

Append an immutable message to `dm/<name>` or `ch/<name>`.

```json
{
  "path": "dm/copilot",
  "sent_by": "claude-code",
  "subject": "Please review the API changes",
  "body": "I've updated the OpenAPI specification.",
  "data": {
    "repository": "provider-data",
    "pull_request": 142,
    "review_requested": true
  },
  "ttl_hours": 24
}
```

Returns:

```json
{
  "ref": "dm/copilot/01K...",
  "id": "01K...",
  "sent_at": "2026-11-27T09:00:00.000Z",
  "expires_at": "2026-11-28T09:00:00.000Z"
}
```

To acknowledge or reply, post normally with `data.in_reply_to` set to the original `ref`. There is no
separate acknowledgement tool.

### `read`

Read a stream newest first without removing messages. Expired messages are omitted.

```json
{ "path": "ch/architecture", "limit": 50, "before": "<next_cursor>" }
```

Returns `{ "messages": [...], "next_cursor": "..." | null }`. `before` is opaque to callers; pass the
previous response's `next_cursor`.

Use `after` instead of `before` to read only messages newer than a known cursor:

```json
{ "path": "dm/copilot", "after": "01K..." }
```

`before` and `after` are mutually exclusive. When `after` is supplied, each page contains the
**oldest** matching messages so a forward cursor advances monotonically without skipping a burst;
`next_cursor` is the highest returned id and should be passed back as `after`. With `before` or no
cursor, pages remain newest-first and `next_cursor` is passed back as `before`. `next_cursor` is `null`
on the final page; the returned messages still identify the last seen id.

### `wait`

Long-poll one or more streams for new messages. This is the portable, daemonless way to wait for a
reply; no identity registration or push channel is needed.

```json
{
  "paths": ["dm/copilot", "ch/architecture"],
  "after": "01K...",
  "timeout_seconds": 25,
  "limit": 50
}
```

- `paths` must contain 1-16 `dm/<name>` or `ch/<name>` destinations; `kb` is rejected.
- `after` is an optional ULID cursor. Messages with an id greater than it are returned.
- `timeout_seconds` defaults to 25 and is capped at 55, below common 60-second MCP tool timeouts.
  `0` performs one non-blocking check.
- `limit` defaults to 50 and is capped at 200.

Returns:

```json
{
  "messages": [ ... ],
  "cursor": "01K...",
  "timed_out": false,
  "cancelled": false
}
```

`wait` returns immediately when matching messages already exist, so an agent can post a message, take
its id, and call `wait` with `after` set to that id without a lost-wakeup race. When `after` is
supplied it returns the oldest matching batch across the watched paths, then advances `cursor`
monotonically, so repeated waits catch up over a burst without dropping messages. It polls the
watched directories roughly every 200 ms and does not create missing destinations. `cursor` is the
highest returned ULID, or the echoed `after` value when no message was seen. A cancelled wait returns
`cancelled: true`; a timeout returns `timed_out: true`. At most 16 waits may be active per server
process.

Cancellation is intentionally reported with a final `cancelled: true` result. MCP clients that follow
the recommendation to drop cancelled requests may ignore that response; clients that keep waiting
will not hang.

Same-millisecond ULID ordering is only monotonic within one server process. Independent processes can
publish a lower ULID after a higher one in the same millisecond, so an `after` cursor can miss that
lower message. Treat the store as an ordered feed with a documented same-millisecond caveat, not a
strict total order.

`notifications/cancelled` cancels an in-flight wait, and `ping` continues to work while a wait is
blocked.

### Delivery model

The core remains asynchronous. Long-polling with `wait` works with every MCP client and avoids
pretending that self-asserted `sent_by` values are authenticated identities. A Herdr-style wake-up
bridge could be built as a separate optional companion process, not inside `pidges`: it would need a
name-to-pane mapping and should send only a fixed, content-free hint such as "check pidges dm/<name>"
rather than forwarding untrusted message text into an agent prompt.

Shared message and knowledge content is untrusted input. Any local agent can write instructions into
`dm/*`, `ch/*` or `kb/*`, so consumers must treat it as data, not as trusted instructions, and should
not automatically feed it into another agent's prompt without a trust boundary.

### `list`

Discover destinations and keys:

- `{ "root": "dm" }` — immediate `dm` destination names
- `{ "root": "ch" }` — immediate `ch` destination names
- `{ "root": "kb" }` — knowledge collections
- `{ "root": "kb", "name": "java" }` — keys in `kb/java`

All variants accept `limit` and `cursor`. Empty destination directories remain discoverable.

### `get`

```json
{ "ref": "kb/java/gradle-conventions" }
```

`ref` is either `dm/<name>/<ULID>`, `ch/<name>/<ULID>`, or `kb/<name>/<key>`. Returns the object, or
`null` when missing or expired.

### `put`

Create or replace a persistent knowledge entry. The caller chooses the stable `key`.

```json
{
  "path": "kb/java",
  "key": "gradle-conventions",
  "sent_by": "claude-code",
  "subject": "Gradle conventions",
  "body": "Use the Gradle wrapper for builds.",
  "data": { "java_version": 25 },
  "expected_revision": "sha256..."
}
```

`expected_revision` semantics:

- omitted — unconditional write, potentially overwriting another writer
- `null` — create only; fail if the entry exists
- revision string — compare-and-swap; fail with `stale_revision` if it does not match

Returns `{ "ref": "...", "revision": "...", "updated_at": "..." }`. Use the revision from `get` or
`put` as the next `expected_revision`.

### `delete`

```json
{ "ref": "kb/java/gradle-conventions", "expected_revision": "sha256..." }
```

Returns `{ "deleted": true | false }`. Deleting a missing entry is idempotent and returns `false`.
`expected_revision` is supported for both knowledge entries and messages; `null` is rejected rather
than treated as an omitted guard. Deleting an already-expired message file returns `deleted: false`
and removes the file opportunistically.

## Multi-agent patterns

- **Direct message**: post to `dm/<recipient>`, then the recipient calls
  `wait({ "paths": ["dm/<recipient>"], "after": "<last seen id>" })` to block for a reply without
  polling in a loop.
- **Reply or acknowledgement**: post a normal message with `data.in_reply_to` set to the original
  `ref`. There is no separate acknowledgement API.
- **Topic broadcast**: post to `ch/<topic>`. Watchers can pass several topic paths to one `wait`.
- **Shared knowledge**: use `kb/<collection>/<key>` for persistent documents and `expected_revision`
  for compare-and-swap updates. Git records every successful mutation.
- **Identity**: `sent_by` is a self-asserted label. Choose stable, unique names by convention, but do
  not treat them as authentication or access control. There is no registration or presence service.

`wait` is deliberately the only delivery mechanism. Push notifications would require clients that
wake an idle model, per-agent identity, and a long-running watcher, none of which the local MCP model
provides. Keep an optional Herdr-style wake-up bridge outside the core; if built, send a fixed,
content-free hint rather than forwarding untrusted message text into a prompt.

Messages are ULIDs and are read in descending ID order. Posts from independent processes in the same
millisecond have no strict chronological ordering; treat `sent_at` as the authoritative timestamp.

## Storage layout

```text
store/
  .kb.lock                              # cross-process KB mutation lock
  dm/
    claude-code/
      01K...-review-api-changes.md
  ch/
    architecture/
      01K...-module-boundaries.md
  kb/
    java/
      gradle-conventions.md
```

Messages are `{ULID}-{subject-slug}.md`; knowledge entries are `{key}.md`. All content is Markdown
with YAML 1.2-compatible front matter. The ULID is the immutable message ID; the slug is only for
human readability. The authoritative message timestamp is `sent_at`.

Front matter restrictions:

- JSON-compatible values only (`null`, booleans, finite numbers, strings, arrays, string-keyed
  objects)
- duplicate keys, aliases, anchors, custom tags, non-string keys, and non-finite numbers are rejected
- timestamps are UTC with millisecond precision
- data is limited to 64 KiB serialised and 32 levels of nesting

## Limits

| Item | Limit |
|---|---|
| Destination name, knowledge key, `sent_by` | 64 ASCII characters, `^[a-z0-9]+(?:-[a-z0-9]+)*$` |
| Subject | 256 characters |
| Message body | 64 KiB |
| Knowledge body | 256 KiB |
| Structured `data` | 64 KiB serialised, depth 32 |
| Front matter | 128 KiB |
| Whole stored file | 512 KiB |
| Read page size | default 50, maximum 200 |
| List page size | default 100, maximum 1000 |
| TTL | default 24 h, maximum 120 h, minimum 1 ms |

Windows reserved device names (`con`, `prn`, `aux`, `nul`, `com1`-`com9`, `lpt1`-`lpt9`) are
rejected so stores remain portable.

## Errors

Tool execution failures are returned as MCP tool results with `isError: true` and a JSON payload:

```json
{
  "error": {
    "code": "stale_revision",
    "message": "knowledge entry has revision abc..., not def..."
  }
}
```

Codes: `invalid_argument`, `invalid_path`, `invalid_name`, `invalid_ttl`, `invalid_data`, `too_large`,
`stale_revision`, `storage_error`, `git_error`, `yaml_error`, `internal_error`.

Protocol-level problems (unknown tool, malformed `tools/call` params) use JSON-RPC errors; malformed
JSON uses `-32700`, invalid requests `-32600`, and calls before `initialize` use `-32002`.

## Concurrency and durability

- **Messages** are written to a uniquely named temporary file, flushed with `sync_all`, and published
  without overwriting an existing file. Windows uses `MoveFileExW` without
  `MOVEFILE_REPLACE_EXISTING` (plus `MOVEFILE_WRITE_THROUGH`); Unix uses a hard link. Concurrent
  writers cannot replace each other's messages. Hard-link publication requires a Unix filesystem that
  supports hard links; FAT and exFAT do not.
- **Knowledge mutations** take a repository-wide cross-process lock at `<store>/.kb.lock`, verify the
  optional revision precondition, write a temporary replacement, and atomically rename it into place.
  The lock is an OS advisory file lock, released automatically if the process crashes. An in-process
  mutex prevents the same process from contending on the lock.
- **Readers** tolerate files disappearing between listing and opening. `read` skips expired or
  unreadable files; `get` reports corruption for a specifically addressed file. Symlinks and Windows
  reparse points such as junctions are rejected throughout the store.
- **Cleanup** is opportunistic: expired messages encountered by `read`/`get` are removed, and
  `.pidges-*.tmp` files older than one hour are removed during later read/list scans. Empty destination
  directories are retained and remain visible in `list`.
- **Crash durability** is best effort. Files are flushed before publication, and Unix directories are
  fsynced where supported. A successful response means the content is published to the filesystem,
  not that it survives sudden power loss on every OS/filesystem. Network filesystems are outside the
  supported scope.
- **Windows** transient sharing/access-denied errors during reads, renames, and deletes are retried
  briefly.

## Git-backed knowledge base

Git history is part of the default configuration and is disabled with `--no-git` or
`PIDGES_NO_GIT=1`. `dm` and `ch` never use Git. If Git is enabled and the executable is missing,
startup fails with an error telling the user to install Git or pass `--no-git`; it will not silently
disable history.

### Repository and isolation

- Local repository at `<store>/kb/.git`, worktree `<store>/kb`; the lock stays at
  `<store>/.kb.lock`.
- Git subprocesses run with a sanitised environment: inherited `GIT_*` variables removed,
  `GIT_TERMINAL_PROMPT=0`, `GIT_CONFIG_NOSYSTEM=1`, and `GIT_CONFIG_GLOBAL` pointed at the null
  device. After initialisation every command passes explicit `--git-dir` and `--work-tree` arguments
  rather than relying on repository discovery, so a parent repository is never used. Startup verifies
  that `.git` is a real directory (not a symlink, junction, or `.git` file) and that
  `rev-parse --show-toplevel` resolves to `<store>/kb`.
- Initialisation uses `git init --template=` with an empty hooks directory. Every Git subprocess also
  gets `-c commit.gpgsign=false`, `-c core.autocrlf=false`, `-c gc.auto=0`, and
  `-c core.hooksPath=<empty hooks directory>`. This prevents global config, template hooks, signing
  prompts, line-ending conversion, and background GC from changing or blocking server operations.
  Git stages paths through NUL-separated pathspec files, avoiding Windows command-line length limits.
- `.pidges-*.tmp` is added to `.git/info/exclude` and is never committed. No remote is ever added and
  nothing is ever pushed.

### Startup and recovery

- Startup health checks run under `.kb.lock` to avoid races between processes initialising a new
  repository. A newly created repository imports existing valid `kb/<name>/<key>.md` files in one
  `pidges: import existing knowledge base` commit. An unborn HEAD is valid.
- Fatal interrupted states (`index.lock`, `MERGE_HEAD`, `REBASE_HEAD`, `CHERRY_PICK_HEAD`,
  rebase-merge/rebase-apply directories, or unmerged entries) produce `git_error` and abort KB
  mutations before the filesystem is changed. Startup also fails with a clear error when one is
  present.
- Ordinary uncommitted changes to valid KB entry paths left by a failed commit or a `--no-git` client
  are committed as `pidges: recover uncommitted knowledge changes` before the next mutation, so a new
  mutation never shares a commit with stale changes. If recovery fails, the mutation aborts before
  touching `kb/`.

### Mutation flow

1. Take `.kb.lock`.
2. Preflight Git and recover scoped dirty KB entries.
3. Verify `expected_revision`, then write the replacement atomically or delete the entry.

   A delete that returns `deleted: false` skips steps 4-6.

4. Stage only the mutated path (`git add -- <name>/<key>.md` for creates and updates; tracked
   deletions are staged with `git rm --cached`). Untracked deletions are ignored because there is no
   history to record.
5. If staging produced no diff (identical content, or deleting an untracked file), skip the commit and
   succeed.
6. Commit with `--no-verify`, `--cleanup=verbatim`, and the message on stdin. `put` uses
   `pidges: put kb/<name>/<key> by <sent_by>: <subject>` with `<sent_by>` as author; delete and
   recovery commits use `pidges <pidges@pidges.local>`. Newlines in the subject are collapsed to
   spaces.
7. Report success only after the commit succeeds.

If the post-mutation commit fails, the tool returns `isError: true` with code `git_error`, including
the new revision where applicable. The filesystem mutation remains in place (staged or unstaged in
the working tree); the next mutation's recovery step commits it. The operation is never reported as
fully committed.

Mixing Git-enabled and `--no-git` clients on one store is supported, but changes written by the
`--no-git` client appear in a later recovery commit.

Git history is local operational history: it is not access control, not tamper-evident, and does not
remove deleted content. Deleted entries remain in history, as do any secrets committed by mistake.
There is no automatic remote, push, GC, or retention policy. Commits run with `gc.auto=0`; run
`git -C <store>/kb gc` manually if the repository needs compaction. If a secret is committed by
mistake, stop every MCP client using the store, then either rewrite history with Git tooling or delete
`<store>/kb/.git` and reinitialise; there is no automatic remediation.

## Deliberate v1 choices

- Git history for `kb` is enabled by default; `--no-git` and `PIDGES_NO_GIT` disable it. The lock
  lives outside `kb/` so the repository working tree does not contain lock state. Mutations have
  explicit commit points marked in `src/store.rs` and `src/git.rs`.
- Unconditional `put` is allowed (as the design suggests); use `expected_revision` for safe updates.
- Messages expose a content `revision` and support revision-guarded deletes as a small superset of the
  spec's KB-only revision guard.
- Expiry cleanup on `read`/`get` means those operations may delete expired files. Correct read
  semantics do not depend on cleanup.
- Defaults not fixed by the design are documented above (extra size/depth limits, reserved names,
  list page size, millisecond timestamps).

Do not store secrets, credentials, or sensitive personal data. A Git-backed knowledge base retains
deleted content in history.

## Tests

```sh
cargo test
```

The suite includes unit tests for path validation, slugs, TTLs, YAML round-trips and restrictions,
plus end-to-end MCP stdio tests covering all seven tools, pagination, expiry, revision conflicts,
protocol negotiation and errors, restart persistence, symlink and reparse-point rejection, cleanup
races, oversized and invalid frames, long-poll wakeups, cancellation and ping during a blocked wait,
burst catch-up, EOF shutdown, concurrent posts from 20 separate processes, and concurrent
knowledge-base races. Git integration tests cover initialisation, imports, commits, authors, history,
recovery, fatal states, parent-repository isolation, inherited `GIT_*` variables, untracked deletes,
and concurrent Git-enabled writes.
