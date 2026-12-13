# Quirks

Deliberate deviations from the reference, specification or obvious expectation, and defects
knowingly left unfixed. It answers one question: **is this a bug, or a decision?**

**Look here before "fixing" anything that looks wrong.** This is the only file in the structure that
says _do not change this_, and the reader most likely to need telling is a coding agent, which reads
deliberate strangeness as a defect and corrects it. Every entry names the code it governs, so a
search for the symbol finds the entry rather than requiring someone to read the whole file first.

Two kinds of entry, and the distinction matters:

- **Deliberate** - we differ on purpose, and intend to keep differing.
- **Accepted-wrong** - we know this is incorrect and have not fixed it. Usually there is a test
  asserting today's incorrect output, which is why recording it matters: without an entry here, the
  next person "fixes" the test and reintroduces the behaviour it was pinning.

---

## Warm open is at the limit and the other latency targets are missed

- **Kind:** accepted-wrong
- **Where:** the latency checks in `examples/benchmark.rs` - `open_p95`, `recall_p95`,
  `cold_recall_p95` and `rebuild_median`
- **Expected:** warm open under 50 ms; cached-burst and cold-cache recall under 15 ms p95; full
  rebuild under 300 ms
- **Actual:** all four latency checks fail: warm open is at the 50 ms limit, cached-burst and
  cold-cache recall are above 15 ms p95, and full rebuild is above 300 ms. The benchmark exits
  non-zero; the measured values are in research note 0001.
- **Why:** `2.0.0-rc.1` kept the local MVP and deferred optimisation until a real workload showed
  which latency mattered. The project was archived before that, so the release was withheld rather
  than the targets being declared met.
- **Pinned by:** no passing test. The benchmark gate asserts the targets and fails them.
- **Expires when:** the code is optimised, or the targets are relaxed with evidence.

## A cross-process write or hand edit can be invisible to recall for up to one second

- **Kind:** deliberate
- **Where:** `SCAN_CACHE_TTL` and `scan_states_cached` in `src/store.rs`
- **Expected:** a write or hand edit is immediately visible to every process
- **Actual:** local mutations invalidate the scan cache immediately; another process's write or a
  hand edit becomes visible within a one-second window
- **Why:** it avoids a stat scan on every recall and keeps recall from spawning Git on a clean index
- **Pinned by:** no test for the window itself; the cross-process sharing tests cover local
  invalidation
- **Expires when:** the cache is removed or made event-driven

## `updated_by` is self-asserted and never authorises anything

- **Kind:** deliberate
- **Where:** `updated_by` in `src/memory.rs`; §3.10 of `docs/spec.md`
- **Expected:** attribution identifies the writer
- **Actual:** the caller supplies any label; it is provenance, not authentication, and any local
  client can write to the store
- **Why:** the server is local stdio with no account or access control; authentication arrives only
  with network deployment
- **Pinned by:** none; it is a trust boundary, not a testable behaviour
- **Expires when:** network deployment adds authenticated identity

## A v1 store is rejected rather than migrated

- **Kind:** deliberate
- **Where:** `reject_v1_layout` in `src/store.rs`
- **Expected:** an upgrade path from the previous store layout
- **Actual:** a store containing `dm/`, `ch/`, `kb/` or `.kb.lock` fails with a compatibility error;
  v2 requires a fresh store
- **Why:** this is a clean redesign with no existing users to migrate, and a migration path would
  preserve a shape v2 deliberately dropped
- **Pinned by:** `store_rejects_a_v1_layout` in `tests/mcp.rs`
- **Expires when:** never for v1; a future migration tool would replace this entry

## A successful write can leave the index stale

- **Kind:** deliberate
- **Where:** `index_stale` in `src/store.rs` and `src/mcp.rs`
- **Expected:** a successful mutation means the index reflects it
- **Actual:** if the Git commit succeeds and the index update fails, the tool returns success with
  `index_stale: true`; recall repairs the index
- **Why:** the index is derived and must never be a second source of truth; failing the write would
  be worse than repairing a disposable view
- **Pinned by:** the normal-path `index_stale` assertions in `tests/mcp.rs`; no test forces the
  failure path
- **Expires when:** never while the index is derived

## Git is required

- **Kind:** deliberate
- **Where:** the CLI in `src/main.rs` and the repository code in `src/git.rs`
- **Expected:** Git history is optional, as it was in v1 with `--no-git`
- **Actual:** Git is required; there is no `--no-git` mode and no `PIDGES_NO_GIT` variable
- **Why:** canonical truth includes Git; see ADR-0005
- **Pinned by:** `git_is_required_and_no_no_git_flag_exists` in `tests/git.rs`
- **Expires when:** never while Git is canonical
