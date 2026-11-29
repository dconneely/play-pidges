# Glossary

Terms that mean something specific in this project, and ordinary words used precisely.

Two things earn an entry: a domain term a newcomer would not know, and - more importantly - a common
word this project uses in a narrower sense than usual. The second kind causes the misunderstandings,
because nobody thinks to look it up.

Definitions live here once. Every other document links rather than re-defining.

---

**Memory** - one durable Markdown document at `<collection>/<key>`, holding a subject, a kind, a
status, optional tags and sources, and a body. The unit of knowledge the vault stores.

**Memory record** - the validated front matter and body of one memory, as returned by `get`.
Includes superseded and deprecated records.

**Collection** - a flat namespace for memories. `global` is machine-wide; `repo-<name>` is
repository-specific; `topic-<name>` is a cross-repository topic. Collections do not nest.

**Key** - the stable identifier of a memory within its collection. Chosen by the writer, never a
generated identifier or timestamp.

**Ref** - the `<collection>/<key>` string that identifies a memory.

**Revision** - the server-generated value used to detect concurrent changes. Supplied to
`expected_revision` for compare-and-swap and returned by every write.

**Kind** - what sort of claim a memory makes: `fact` (a durable statement about the environment),
`decision` (a chosen approach and its reason) or `gotcha` (a non-obvious failure mode and its
workaround).

**Status** - where a memory sits in its lifecycle: `active`, `superseded` or `deprecated`.

**Active** - current truth. The only status returned by default recall.

**Superseded** - replaced by another memory, with a `superseded_by` ref. Hidden from default recall.

**Deprecated** - retired without a replacement, with an optional reason. Hidden from default recall.

**Supersession** - replacing a memory atomically: the new memory is written and the predecessor is
marked `superseded` in one Git commit.

**Tag** - a hierarchical lowercase label such as `topic/git/pathspec`. A requested tag matches
itself and its descendants. A lightweight taxonomy, not an ontology.

**Stale** - a `fact` or `gotcha` not updated for 90 days. A warning returned with the memory, never
a filter. Decisions do not decay.

**Store** - the directory holding the vault, the mutation lock and the disposable index. Selected by
`--store` or `PIDGES_STORE`.

**Vault** - the Git worktree of Markdown memories at `<store>/vault`. Canonical truth lives here.

**Index** - the disposable SQLite FTS5 view at `<store>/.index.sqlite`. Derived, rebuildable and
never a source of truth.

**Canonical truth** - the Markdown memories plus their Git history. The index is not part of it.

**Recall** - ranked, scoped, token-budgeted retrieval of memory snippets.

**Snippet** - the bounded excerpt of a memory returned by recall, rather than its full body.

**Context budget** - the approximate `max_chars` allowance for one recall result.

**Control plane** - live coordination: prompting, wake-ups, pane and agent identity, approvals and
orchestration. Herdr owns it.

**Data plane** - durable memory across sessions and clients. `pidges` owns it; it does not
coordinate live agents.

**Benchmark gate** - the automated ranking, leakage, one-shot, overlap and latency criteria a
release must pass. Defined in [`testing.md`](testing.md).

**Dogfood gate** - the 14-day period of real use across at least two agent harnesses that no
automated test can replace.

**Kill switch** - the rule that v2 is not declared shipped if the benchmark or dogfood gate fails.

**One-shot sufficiency** - a query answered within 2,000 characters without a follow-up `get`.

**R-Precision** - precision cut at the number of relevant memories, `R = min(5, |expected|)`. Used
instead of P@5 because exact-identifier queries can have fewer than five relevant memories.
