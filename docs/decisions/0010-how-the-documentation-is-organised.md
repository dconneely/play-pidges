---
status: "accepted"
date: 2026-12-02
decision-makers: David Conneely
---

# 10. How the documentation is organised

## Context and Problem Statement

The repository adopted doc-kit at v0.14.1 under ADR-0001. doc-kit v0.15.0 changes how an adopter
takes a later release: the kit's
[re-adoption record](https://github.com/dconneely/doc-kit/blob/v0.15.0/docs/decisions/0017-how-an-adopter-takes-a-later-release.md)
replaces the incremental update procedure with a full re-adoption, and the release also updates the
decisions index generator and moves the structure check to v0.15.0. The repository's documentation
content and its existing decision records are unchanged; this record decides the structure's
release.

The structure comes from doc-kit v0.15.0. Its decision records, which give the reasons for each
rule, are at `https://github.com/dconneely/doc-kit/tree/v0.15.0/docs/decisions`.

## Considered Options

- Re-adopt doc-kit's structure from scratch at v0.15.0, as that record requires.
- Update the v0.14.1 structure incrementally, as the superseded update procedure did.
- Keep the v0.14.1 structure and take no later release.

## Decision Outcome

Chosen option: "Re-adopt doc-kit's structure from scratch at v0.15.0", because that record makes the
adoption procedure the upgrade mechanism, and a fresh run leaves the repository as close to a first
adoption as its existing content allows.

This record follows ADR-0001, which adopted v0.14.1. Earlier records are kept as written; ADR-0001
is deprecated only when the owner accepts this record.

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
- Bad, because each re-adoption adds a deprecated adoption record.
- Neutral: the decision index is generated, so it must be regenerated when a record changes.

## Confirmation

`prek run doc-kit-check --all-files` passes, and the owner reviews the map and the ADR set.
