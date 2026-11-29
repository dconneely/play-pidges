# Plan

Single ranked backlog, most important first. Entries are **deleted** when done, never annotated - a
plan that accumulates completed entries stops being read.

Each entry is a heading, a tag line, then **one paragraph**. No design; anything longer needs an ADR.

- **Type** - `bug`, `debt`, `feature` or `docs`.
- **Importance** - `low`, `medium`, `high`: what it costs to keep not doing this.
- **Effort** - `low` under a day, `medium` under a week, `high` larger or not yet known.

## Run the 14-day dogfood gate

**Type:** feature - **Importance:** high - **Effort:** high

Install the MCP server and skill on this machine, seed real memories, and use the vault for 14 days
across at least two agent harnesses. Record whether agents call `recall`, how often it helps and how
many genuinely useful memories accumulate; stop if recall is unused or fewer than about 20 useful
memories appear.

## Decide the cold-recall and rebuild latency targets

**Type:** debt - **Importance:** high - **Effort:** medium

On the dogfood workload, either meet the latency gate in `docs/testing.md`, or relax the targets with
evidence. All four latency checks currently fail.

## Tune BM25 weights and the stale threshold from the benchmark

**Type:** debt - **Importance:** medium - **Effort:** medium

Use the benchmark to choose the field weights and the 90-day staleness threshold rather than the
design-time guesses, and record the result in `docs/research/0001-does-pidges-beat-rg.md`.

## Check the documentation structure in review or CI

**Type:** docs - **Importance:** medium - **Effort:** low

Run `sh tools/doc-kit-check.sh` from the repository root when an artefact is added or removed, and
wire it into review or CI if a suitable runner exists, so the map cannot silently drift.

## Reconsider history and `get(commit=...)` after the dogfood gate

**Type:** feature - **Importance:** low - **Effort:** high

Add commit-level memory history only if the MVP passes and the dogfood period shows a real need for
it; Git remains the human audit path meanwhile.

## Reconsider document-root indexing on user evidence

**Type:** feature - **Importance:** low - **Effort:** high

Re-evaluate indexing repository documentation only if users report that an empty vault is why they do
not adopt pidges. The reasons it is out of scope now are in ADR-0003.

## Reconsider embeddings on demonstrated lexical misses

**Type:** feature - **Importance:** low - **Effort:** high

Add vector search only when real queries show lexical recall missing relevant memories; the
benchmark must show the gain over the current FTS5 baseline. See ADR-0004.

## Defer network deployment until cross-machine demand

**Type:** feature - **Importance:** low - **Effort:** high

Do not start the network MCP server until cross-machine demand is demonstrated. If it is, start with
read-only Streamable HTTP behind TLS and authentication, with the store on local disk. See ADR-0007.
