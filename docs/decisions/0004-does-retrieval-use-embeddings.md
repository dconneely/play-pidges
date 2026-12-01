---
status: "accepted"
date: 2026-12-01
decision-makers: David Conneely
---

# 4. Does retrieval use embeddings?

## Context and Problem Statement

FTS5 lexical retrieval is strong on identifiers, error strings and exact tool names, which dominate
engineering memory. It is weaker on paraphrase: a query that shares meaning but not words may miss a
relevant memory. Embeddings would improve paraphrase recall, but they require a model runtime or a
daemon, add tens to hundreds of megabytes of packaging, slow process startup, and introduce opaque
ranking that is hard to explain or tune.

The question is whether the project adds that cost before the lexical baseline has been shown to
miss real queries.

## Considered Options

- FTS5 lexical retrieval only (chosen)
- Hybrid FTS5 plus vector search
- Vector search only

## Decision Outcome

Chosen option: "FTS5 lexical retrieval only", because engineering memory is dense with exact
identifiers where BM25 is strong, and no benchmark yet shows lexical recall missing real queries.

### Consequences

- Good, because the server stays a single small binary with no model runtime or daemon.
- Good, because ranking is deterministic and explainable, and exact identifiers match reliably.
- Good, because the index is disposable and rebuilds without model state.
- Bad, because paraphrase and synonym queries can miss relevant memories.
- Bad, because adding embeddings later will require a new index member and a migration for existing
  stores.
- Neutral: the benchmark, not design-time intuition, decides whether the gap is real.
