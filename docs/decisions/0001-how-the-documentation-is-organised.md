---
status: "accepted"
date: 2026-12-02
decision-makers: David Conneely
---

# 1. How the documentation is organised

## Context and Problem Statement

The repository's documentation grew around a release candidate, and now mixes kinds of fact that
change at different rates. `README.md` carries orientation, the tool contract, storage, limits,
security, the benchmark gate and the test summary in 447 lines. `docs/pidges-v2-design.md` mixes
current behaviour, rejected alternatives, measured results and open decisions in 669 lines.
`docs/status.md` and `bench/README.md` repeat gate numbers that also appear in the design. Several
agent sessions work in the repository; each is a new reader that inherits the reasoning without
having seen it made. Nothing says where a new fact belongs, and the same fact has several homes.

The structure comes from doc-kit v0.15.0. Its decision records give the reasons for each rule.

## Considered Options

- Adopt doc-kit's structure
- Keep everything in one `README.md` or `AGENTS.md`
- Keep the current documentation as it is

## Decision Outcome

Chosen option: "Adopt doc-kit's structure", because repeated agent sessions need one routing rule
for where a fact belongs, and the existing pages mix facts whose mutability differs.

Deviations from the kit: none.

### Consequences

- Good, because each fact has one home, and `DOC-MAP.md` says which.
- Good, because completed plan entries are deleted, so the plan stays a list of open work.
- Good, because the changelog lists only effects users can see, so it does not become a commit log.
- Good, because only the owner accepts or changes a decision record, so nothing an agent session
  writes binds until the owner says so, and each record stays the current answer to its question.
- Good, because the specification states current behaviour, not how it came to be.
- Good, because research notes state the current finding and its confidence, not how it was reached,
  and findings with sources are not lost in commit messages and comments.
- Good, because prose links to machine-readable contracts rather than restating them.
- Good, because text, code comments included, states what is true rather than recounting its
  history.
- Good, because the paths match doc-kit's, so its checker and index generator apply directly.
- Bad, because the map must name every documentation file, and someone has to keep it so.
- Bad, because migrating existing documentation proceeds one document at a time, with no end date.
- Neutral: the decision index is generated, so it must be regenerated when a record changes.

## Confirmation

`prek run doc-kit-check --all-files` passes, and the owner reviews the map and the ADR set.
