---
status: "accepted"
date: 2026-12-01
decision-makers: David Conneely
---

# 8. Which memory fields are deliberately absent?

## Context and Problem Statement

A memory record carries a subject, kind, status, tags, sources, optional structured data and
timestamps. Several further fields were considered and left out: confidence scores, a pinned flag,
`valid_until`, `verified_at`, free-form related links, and typed entities or graph edges. Each looks
useful in isolation. Without a record, a later contributor is likely to add one as an improvement
and reintroduce the problem it was meant to avoid.

## Considered Options

- Carry a confidence score on each memory
- Add a `pinned` flag
- Add `valid_until` and `verified_at`
- Add free-form `related` links
- Add typed entities and graph edges
- Exclude all of these fields (chosen)

## Decision Outcome

Chosen option: "Exclude all of these fields", because each adds metadata that the writers do not
maintain reliably, and the existing fields cover the useful cases:

- confidence scores are not calibrated by language models, so a number would look precise without
  being meaningful;
- `pinned` competes with always-loaded harness instructions and has no clear owner;
- `valid_until` and `verified_at` are populated unreliably, and staleness already warns without
  pretending to verify;
- free-form `related` links rot as keys change, while `sources` and tags stay useful;
- typed entities and graph edges need a schema that model output does not populate consistently, and
  dangling edges cost more to maintain than they return.

### Consequences

- Good, because the schema stays small enough to validate and explain.
- Good, because no field pretends to carry a confidence or verification the server cannot establish.
- Bad, because there is no built-in way to pin a memory or give it an explicit expiry.
- Neutral: `sources`, `tags`, `status` and the plan cover provenance, grouping and retirement.
- Neutral: any of these fields can return as a new decision if real use shows the need.
