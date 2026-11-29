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
pidges             P@5 0.450  R-Prec 0.869  R@5 0.944  MRR 1.000
naive rg           P@5 0.315  R-Prec 0.458  R@5 0.696
disciplined rg     P@5 0.365  R-Prec 0.598  R@5 0.798
scoped rg (extra)  P@5 0.410  R-Prec 0.640  R@5 0.873

delta vs naive        R-Prec +41.0 pp
delta vs disciplined  R-Prec +27.1 pp  R@5 +14.6 pp
delta vs scoped rg    R-Prec +22.9 pp  R@5  +7.1 pp

active leakage        0 queries
one-shot              100.0%
overlap related       100.0% Recall@3
overlap unrelated     0.0% false positives

warm open p95         17 ms
recall p95            3 ms
rebuild median        262-447 ms across runs
zero Git spawns       true
```

The automated gate is not stable on this Windows host: the full rebuild target of 300 ms is
sometimes met and sometimes missed, and the stronger collection-scoped `rg` baseline is below the
+10 pp Recall@5 target. Per the design's kill switch, v2 is not declared shipped. The 14-day dogfood
period across at least two agent harnesses is also still pending.
