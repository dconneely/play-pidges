# pidges status

As of 29 November 2026. Version `2.0.0-rc.1`. Local `main` only; nothing has been pushed.

## Ready

- Five-tool memory vault: `remember`, `recall`, `get`, `forget`, `list`.
- Markdown plus Git canonical state, disposable SQLite FTS5 index.
- Lifecycle, atomic supersession, stale warnings, hierarchical tags and indexed tag lookup.
- Cross-process locking, Git recovery, corrupt-index rebuilds and concurrent writer/reader tests.
- Agent skill at `.agents/skills/pidges`, with setup, per-agent MCP configuration, a global
  `AGENTS.md` block and an opt-in installer.
- 18 unit tests, 8 Git tests, 35 MCP tests and 1 ten-writer/reader test. Formatting and Clippy are
  clean.

## Not ready

The automated benchmark passes ranking, leakage, one-shot and overlap criteria:

- R-Precision 0.894 versus 0.500 for naive `rg`, 0.648 for disciplined `rg` and 0.690 for a stronger
  collection-scoped baseline.
- Recall@5 0.977; zero active-record leakage; one-shot 100%; overlap 100% Recall@3 with 0% false
  positives.

It fails the latency criteria:

- warm open p95 around 50 ms, at the limit;
- cached-burst recall p95 24 ms;
- cold-cache recall p95 18 ms;
- full rebuild median 334 ms.

The 14-day dogfood period across at least two agent harnesses has not happened. Per the design's
kill switch, `2.0.0-rc.1` is not declared shipped.

## Next actions

1. Install the MCP server and skill on this machine, seed a few real memories, and dogfood for 14
   days across Claude Code, OpenCode and Antigravity.
2. Record whether agents actually call `recall`, how often it helps, and how many genuinely useful
   memories accumulate. Stop if recall is unused or fewer than about 20 useful memories appear.
3. On the same real workload, decide whether to optimise cold recall and rebuild or relax those
   targets with evidence.
4. Do not start network deployment until cross-machine demand is demonstrated. If it is, read
   Appendix A of `docs/pidges-v2-design.md`; start with read-only Streamable HTTP behind TLS and
   authentication, with the store on local disk.

## Commands

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo run --release --example benchmark
```

The benchmark fixtures and methodology are in `bench/README.md`.

## Local state

- Repository: `<repo-root>`
- Installer: `.agents/skills/pidges/assets/install.ps1`
- Design: `docs/pidges-v2-design.md`
- Skill: `.agents/skills/pidges/SKILL.md`
