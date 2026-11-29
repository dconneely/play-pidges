# Benchmark fixtures

These fixtures drive `cargo run --release --example benchmark`, the automated part of the v2
benchmark gate described in [`../docs/pidges-v2-design.md`](../docs/pidges-v2-design.md).

## Files

- `corpus.jsonl`: 200 memories across `global` and four repository collections.
  - 40 active replacement records paired with 40 superseded predecessors;
  - 20 deprecated records;
  - 100 other active records: 40 gotchas, 30 decisions and 30 facts.
- `queries.jsonl`: 40 queries, ten each for exact identifiers, current-truth pairs, conceptual or
  tag queries, and scoped repository onboarding. Each query lists its expected active refs.
- `overlap.jsonl`: 80 advisory-overlap probes, 40 related to a replacement and 40 unrelated.

The fixtures were authored independently by the partner agent from the design brief, then reviewed
and corrected by the implementation agent. They are JSONL so that a human can audit or extend them
without changing the harness.

## Metrics

The gate uses **R-Precision** (`P@R`, cut off at `R = min(5, |expected|)`) and **Recall@5**.
Standard P@5 is reported but is not a gate: several queries, especially exact identifier lookups, have
fewer than five relevant memories, so P@5 cannot reach the required delta even with perfect ranking.
MRR@5 is also reported as a diagnostic.

The harness compares against:

- naive `rg` over the full vault, ranked by match count and path;
- a disciplined folder using `rg --glob '!archive/**'` with superseded and deprecated records moved to
  `archive/`.

It also checks leakage of non-active records, one-shot sufficiency within 2,000 characters, related
and unrelated overlap advice, warm open, recall latency, zero Git spawns during recall, and full
rebuild time over 1,000 records.

## Latest run

Windows, release build, 29 November 2026:

```text
pidges             P@5 0.470  R-Prec 0.894  R@5 0.977  nDCG@5 0.968  MRR 1.000
naive rg           P@5 0.320  R-Prec 0.500  R@5 0.721  nDCG@5 0.628
disciplined rg     P@5 0.370  R-Prec 0.648  R@5 0.806  nDCG@5 0.760
scoped rg (extra)  P@5 0.410  R-Prec 0.690  R@5 0.873  nDCG@5 0.820

delta vs naive        R-Prec +39.4 pp
delta vs disciplined  R-Prec +24.6 pp  R@5 +17.1 pp
delta vs scoped rg    R-Prec +20.4 pp  R@5 +10.4 pp

active leakage        0 queries
one-shot              100.0%
overlap related       100.0% Recall@3
overlap unrelated     0.0% false positives

warm open p95         50 ms (at the limit)
cached-burst p95      24 ms
cold-cache p95        18 ms
rebuild median        334 ms
zero Git spawns       true
```

The automated gate fails on cold-cache recall and full rebuild latency. Per the design's kill
switch, v2 is not declared shipped. The 14-day dogfood period across at least two agent harnesses is
also still pending.
