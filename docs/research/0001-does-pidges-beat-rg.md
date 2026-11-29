# Does `pidges` beat `rg` on the v2 benchmark corpus?

**Confidence:** high

## Finding

On the 200-memory v2 corpus, `pidges` beats all three `rg` baselines on ranking and current-truth
quality, and passes the leakage, one-shot and overlap gates. It fails every latency gate. The
automated benchmark gate therefore fails, so v2 is not declared shipped.

| Metric      | `pidges` | naive `rg` | disciplined `rg` | scoped `rg` |
| ----------- | -------- | ---------- | ---------------- | ----------- |
| P@5         | 0.470    | 0.320      | 0.370            | 0.410       |
| R-Precision | 0.894    | 0.500      | 0.648            | 0.690       |
| Recall@5    | 0.977    | 0.721      | 0.806            | 0.873       |
| nDCG@5      | 0.968    | 0.628      | 0.760            | 0.820       |
| MRR         | 1.000    | -          | -                | -           |

- Delta over naive `rg`: R-Precision **+39.4 pp**.
- Delta over disciplined `rg`: R-Precision **+24.6 pp**, Recall@5 **+17.1 pp**.
- Delta over scoped `rg`: R-Precision **+20.4 pp**, Recall@5 **+10.4 pp**.
- Active-record leakage: **0 queries**.
- One-shot sufficiency: **100%**.
- Overlap advice: **100%** Recall@3 on related probes, **0%** false positives on unrelated probes.
- Latency: warm open p95 **50 ms**, cached-burst recall p95 **24 ms**, cold-cache recall p95 **18
  ms**, full rebuild median **334 ms**. Zero Git spawns during recall **true**.

The ranking, leakage, one-shot and overlap criteria pass. All four latency checks fail, and the
14-day dogfood gate has not run. See [`../testing.md`](../testing.md) for the gate definitions and
ADR-0006 for why a failed gate withholds the release.

## Evidence

- Fixtures: `bench/corpus.jsonl`, `bench/queries.jsonl` and `bench/overlap.jsonl`; their composition
  and the baseline definitions are in [`../testing.md`](../testing.md).
- Harness: `examples/benchmark.rs`; command `cargo run --release --example benchmark`.
- Run: Windows, release build, 29 November 2026.
- The corpus and queries are synthetic. Confidence is high for this benchmark, not for real-world
  usefulness.

## Dead ends

- **The disciplined folder as the strongest baseline.** A collection-scoped `rg` baseline scores
  higher (R-Precision 0.690), so the result is reported against all three rather than claiming the
  minimum comparator as the best one.
- **Warm open as a comfortable pass.** It is at the 50 ms limit, so the gate fails rather than
  passing with margin.

## Open questions

- Does the ranking advantage hold on real memories and real agent queries, rather than the synthetic
  corpus?
- Does the 14-day dogfood period show that agents call `recall` and that it helps?
- Are the cold-cache recall and rebuild targets the right constraints for this workload, or should
  they be relaxed with evidence?
- Is a collection-scoped `rg` a fair comparator for the way agents actually search a repository?
