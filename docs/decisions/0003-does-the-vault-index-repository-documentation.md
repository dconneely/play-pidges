---
status: "accepted"
date: 2026-12-01
decision-makers: David Conneely
---

# 3. Does the vault index repository documentation?

## Context and Problem Statement

Indexing repository documentation and decision records alongside memories would give a new vault
Day-1 value before any memories accumulate. A red-team review rejected it for v2.0: Git branch
switching silently changes which drafts are indexed; large README and CHANGELOG files dilute ranked
memory recall; indexing third-party Markdown creates a cross-repository prompt-injection surface;
the feature competes with `rg` and IDE search, which also cover source and configuration files; and
heading-chunking heuristics are a maintenance trap.

The question is not whether repository documents are useful. It is whether this service should index
them.

## Considered Options

- Index all repository Markdown, including third-party files
- Index only this repository's decision records and documentation
- Offer bounded read-only document roots with heading chunking
- Do not index repository documentation (chosen)

## Decision Outcome

Chosen option: "Do not index repository documentation", because the vault's value is durable memory
with lifecycle and current truth, and indexing repository files adds branch-dependent state,
dilution and an injection surface without proving it improves retrieval.

A memory MAY still cite a repository path, commit or URL in `sources`; that is provenance, not
indexing.

### Consequences

- Good, because recall is not diluted by README, CHANGELOG or third-party Markdown.
- Good, because switching branches cannot change which drafts are treated as memory.
- Good, because `rg` and the editor remain the search tools for source and configuration files.
- Bad, because an empty vault has no value until memories accumulate, which makes adoption harder.
- Bad, because a user who expects document search must be told it is out of scope.
- Neutral: the feature is deferred, not forbidden; it returns only if users report that an empty
  vault is why they do not adopt.
