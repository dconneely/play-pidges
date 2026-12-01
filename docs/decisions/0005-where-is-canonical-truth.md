---
status: "accepted"
date: 2026-12-01
decision-makers: David Conneely
---

# 5. Where is canonical truth, and what may be lost?

## Context and Problem Statement

The vault needs concurrent writers, a current-truth view, human-readable storage and history. A
SQLite store would make writes and queries simple, but it hides memory from ordinary file tools and
makes Git history a second-class export. A plain Git folder is simple and capable, but it has
last-write-wins updates, partial-file risk and no lifecycle unless every writer follows the same
discipline. The v1 server made Git optional; v2 must decide whether history is part of the contract.

The decision also has to say what may be lost. An index that can be rebuilt is a different promise
from a store that can lose a write.

## Considered Options

- SQLite as the primary store
- Markdown plus Git as canonical truth, with a disposable SQLite index (chosen)
- A plain Git folder without a server
- Markdown plus SQLite with Git optional

## Decision Outcome

Chosen option: "Markdown plus Git as canonical truth, with a disposable SQLite index", because it
keeps memories readable and hand-editable, gives history and blame for free, and lets the index be
deleted or rebuilt without data loss. Git is required as part of that contract.

### Consequences

- Good, because every memory is a Markdown file a person can read, diff and edit by hand.
- Good, because Git history records every mutation, including supersession, without a second log.
- Good, because deleting or corrupting the index loses no data and triggers a rebuild.
- Bad, because every mutation pays for a Git commit before it reports success.
- Bad, because Git is a hard dependency; there is no `--no-git` mode.
- Bad, because the index can lag a successful write, which is reported as `index_stale: true`.
- Neutral: a plain Git folder remains the simpler choice when one agent works in one repository and
  writes are low-contention.
