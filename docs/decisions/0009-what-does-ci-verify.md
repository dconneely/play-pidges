---
status: "accepted"
date: 2026-12-01
decision-makers: David Conneely
---

# 9. What does CI verify, and on which platforms?

## Context and Problem Statement

The suite has been exercised only on Windows, while the code aims to be cross-platform; the untested
risk is platform-specific path, lock and rename behaviour. The documentation checks have run only as
local `prek` hooks, so the map and decision index could drift unnoticed. CI has to close both gaps
without making a release claim depend on a measurement a shared runner cannot reproduce.

## Considered Options

- One Linux job that runs every check, including the benchmark
- A Linux checks job plus a three-OS test matrix, with the benchmark left as a local release gate
  (chosen)
- Three-OS checks and tests, including the benchmark

## Decision Outcome

Chosen option: "A Linux checks job plus a three-OS test matrix, with the benchmark left as a local
release gate", because the matrix catches platform regressions in the suite, while formatting, lint,
documentation and shell checks are platform-independent and cheaper to run once. The benchmark's
latency gates are wall-clock p95 measurements against a baseline recorded on one known machine; a
shared runner cannot reproduce them, and ADR-0006 already makes the benchmark a release gate rather
than a merge gate.

CI runs on every push to `main`, every pull request, and on demand. It runs the commands in
`docs/testing.md`, including `prek run --all-files`, so the local documentation hooks cannot drift
from what CI enforces. A separate daily workflow checks Markdown links, because a cited page can
disappear without any change to this repository.

### Consequences

- Good, because path, lock and rename regressions on Linux or macOS are visible before merge.
- Good, because the doc-kit checks run where a contributor cannot skip them.
- Bad, because every change occupies three test runners instead of one, and one platform's failure
  blocks the change.
- Neutral: CI does not decide release readiness; the benchmark and dogfood gates in ADR-0006 still
  do.

## Confirmation

`.github/workflows/ci.yml` is the check: a pull request that fails formatting, Clippy, the
documentation build, a doc-kit hook or any test on any matrix entry gets a failing status.
