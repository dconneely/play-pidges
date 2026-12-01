---
status: "accepted"
date: 2026-12-01
decision-makers: David Conneely
---

# 6. What must pass before v2 is called shipped?

## Context and Problem Statement

A memory vault can look useful in a demo and fail in daily work. The design therefore ties the
release claim to two kinds of evidence: an automated benchmark against `rg`, and a period of real
use. The risk is shipping on the ranking result alone, or relaxing a failed latency target because
the feature set is otherwise complete.

The question is what evidence is mandatory, and what happens when a mandatory criterion fails.

## Considered Options

- Ship when the benchmark ranking criteria pass
- Ship when the benchmark and the 14-day dogfood gate pass (chosen)
- Ship after dogfood only
- Ship with no formal gate

## Decision Outcome

Chosen option: "Ship when the benchmark and the 14-day dogfood gate pass", because ranking on a
synthetic corpus is necessary but not sufficient evidence that the vault helps real agent sessions.

If any mandatory criterion fails, v2 is not declared shipped. The measured results are recorded in
[`docs/research/0001-does-pidges-beat-rg.md`](../research/0001-does-pidges-beat-rg.md), and open
work is in [`docs/plan/README.md`](../plan/README.md).

### Consequences

- Good, because a release claim is tied to reproducible evidence rather than a feature list.
- Good, because a failed gate withholds the release instead of becoming a footnote.
- Good, because the dogfood period tests whether agents call `recall` at all, which no benchmark
  can.
- Bad, because v2 stays a release candidate while the dogfood period is outstanding.
- Bad, because the latency failures keep the automated gate red even though ranking passes.
- Neutral: the gate can be revised with evidence, but only as a new decision rather than by quietly
  lowering a threshold.
