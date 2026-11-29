# Testing

The test strategy, and - the part that only lives here - what is deliberately **not** covered.

## What is verified

| Layer                | Where                          | What it owns                                                                                                                 |
| -------------------- | ------------------------------ | ---------------------------------------------------------------------------------------------------------------------------- |
| Unit                 | `src/**` (inline `#[cfg(test)]`) | Name grammar, limits, front matter and the YAML subset, index SQL, Git helpers, time and slug behaviour                       |
| Git integration      | `tests/git.rs`                 | Initialisation, import, commit messages and authors, history, recovery of dirty entries, fatal interrupted states, parent-repository isolation, inherited `GIT_*` variables, missing Git and concurrent Git writes |
| MCP end to end       | `tests/mcp.rs`                 | The five-tool surface, create/update/full replace, create-only and compare-and-swap guards, supersession and lifecycle rejection, advisory duplicates, ranked and stemmed recall, filters, hierarchical tags, global scoping, character budgets, staleness, corrupt files, pagination, two-server sharing, index repair, v1 rejection, protocol negotiation and path rejection |
| Concurrency          | `tests/concurrency.rs`         | Ten concurrent writer and reader processes, clean commits and no `SQLITE_BUSY` failures                                        |
| Benchmark            | `examples/benchmark.rs`        | The automated gate below: ranking against `rg`, leakage, one-shot sufficiency, overlap advice, latency, zero Git spawns and rebuild time |
| Documentation        | `prek` hooks (`.pre-commit-config.yaml`) | The map names every documentation file and every named artefact exists; decision records are numbered and statused; the plan has no completed entries |

A new test belongs in the layer that owns the failure. A validation rule belongs in the unit tests; a
failure that needs a real Git repository belongs in `tests/git.rs`; a failure that a client can see
belongs in `tests/mcp.rs`; a race belongs in `tests/concurrency.rs`.

## What is verified only approximately

- **Ranking is measured on a fixed synthetic corpus.** The 200-memory corpus is a proxy for real
  usefulness, not a measure of it. A result on it does not prove that recall helps on a real
  repository.
- **Latency is wall-clock p95 on one Windows machine**, with a release build. The harness warms the
  vault files and one full rebuild before measuring so first-touch antivirus scanning is not counted.
  Other machines and filesystems will differ.
- **Overlap advice is measured on synthetic related and unrelated probes.** 100% Recall@3 and 0% false
  positives on those probes do not guarantee real-world duplicate detection.
- **The one-second scan cache is tested for local invalidation.** The window for another process or a
  hand edit is a stated bound, not a precise measurement.

## What is deliberately not covered

- **The 14-day dogfood period across at least two agent harnesses.** It cannot be automated, and it is
  the final release gate. What would change the answer: a harness that can drive real agent sessions
  and measure whether recall is called and useful.
- **Non-Windows platforms.** The code aims to be cross-platform, but the suite is exercised on Windows
  and there is no CI matrix. The risk is platform-specific path, lock and rename behaviour.
- **Network transport, TLS, authentication, per-agent identity and remote audit.** Out of scope for
  the local MVP; see ADR-0007.
- **Prompt injection and hostile memory content.** Memory is untrusted input and the server does not
  detect injection. The risk is accepted; callers must treat snippets as data.
- **Physical power loss between the two supersession renames.** Recovery of uncommitted working-tree
  files is tested; storage-level durability is not.
- **Semantic duplicate detection.** Overlap advice is lexical by design; no embeddings or semantic
  conflict detection are claimed.

## Running them

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo run --release --example benchmark
prek install
prek run --all-files
```

`prek install` wires the hooks into `.git/hooks` once per clone; `prek run --all-files` runs them
over the whole repository.

The benchmark reads the fixtures in `bench/` and writes only a temporary store. It prints the metrics
below and exits non-zero if an automated criterion fails.

## Benchmark gate

The corpus, queries and overlap probes live in `bench/`:

- 200 memories across `global` and four repository collections: 40 active replacement memories with
  40 superseded predecessors, 20 deprecated records, and 100 other active memories (40 gotchas, 30
  decisions and 30 facts);
- 40 queries: 10 exact identifiers or error strings, 10 current-truth queries that hit superseded
  pairs, 10 conceptual or tag queries, and 10 scoped repository-onboarding queries;
- 80 overlap probes: 40 related to a replacement and 40 unrelated.

The harness compares `pidges` with:

- **naive `rg`** over the full vault, ranked by match count and path;
- **disciplined `rg`**, using `rg --glob '!archive/**'` with superseded and deprecated records moved to
  `archive/`;
- a **collection-scoped `rg`** baseline, reported as an extra.

Gates:

- at least **+20 percentage points R-Precision** over naive `rg`, with **0%** superseded or deprecated
  leakage in default recall;
- at least **+10 percentage points R-Precision and Recall@5** over the disciplined folder;
- **one-shot sufficiency:** at least 85% of queries answered within 2,000 characters without a
  follow-up `get`;
- **overlap advice:** at least 80% Recall@3 on related probes and at most 15% false positives on
  unrelated probes;
- **latency:** warm open under 50 ms; cached-burst and cold-cache recall under 15 ms p95 with zero Git
  spawns; full rebuild under 300 ms;
- **dogfood:** 14 days across at least two agent harnesses, with at least about 20 genuinely useful
  memories and evidence that recall is called.

R-Precision and Recall@5 are the ranking gates. Standard P@5, nDCG@5 and MRR are reported as
diagnostics: P@5 is not a gate because exact-identifier queries can have fewer than five relevant
memories, which caps the best possible score below the required delta.

The measured results and the current gate status are in
[`docs/research/0001-does-pidges-beat-rg.md`](research/0001-does-pidges-beat-rg.md). The benchmark
gate's rationale, and what a failure means for a release, is ADR-0006.
