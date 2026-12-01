---
status: "accepted"
date: 2026-12-01
decision-makers: David Conneely
---

# 7. How is pidges deployed, and when may that change?

## Context and Problem Statement

`pidges` is currently spawned by each MCP client and speaks stdio. The store and index are local
files. Another machine cannot connect to that process or read the store unless it has separate
access to the same files, and pointing a second machine at the store over SMB or NFS is not
supported: SQLite WAL, Git index locks, advisory file locks, rename semantics, mtimes and case
handling are not reliable enough across network filesystems.

A network MCP server would let one process serve clients on other machines. It would also add TLS,
authentication, per-agent identity, authorisation, audit, retention and a larger operational
surface. The question is whether that belongs in v2 now, later, or never.

## Considered Options

- Local stdio only for now (chosen)
- A network MCP server in v2
- Git sync between local stores
- A generic stdio-to-HTTP bridge

## Decision Outcome

Chosen option: "Local stdio only for now", because cross-machine demand has not been demonstrated
and the local store is the only deployment whose locking and durability are understood.

If cross-machine demand becomes real, the first step is read-only Streamable HTTP behind TLS and an
authenticating reverse proxy, with the store on the server's local disk. Writes wait for per-agent
identity and audit. A Git sync mode stays deferred: it introduces merge conflicts, divergent indexes
and no single current truth.

A network server would need more than a transport flag: separate JSON-RPC handling from the stdio
loop; Streamable HTTP sessions, SSE responses, origin checks, request limits and concurrency; TLS,
authentication, per-agent authorisation and per-collection scopes; authenticated identity instead of
self-asserted `updated_by`; and retention, audit, backup and redaction policy. Herdr remains the
control plane.

### Consequences

- Good, because the default deployment has no network attack surface and no account system to run.
- Good, because the local store keeps one writer lock, one Git repository and one index.
- Bad, because remote, CI and ephemeral agents cannot share the vault.
- Bad, because there is no central backup, audit, access control or secret scanning.
- Neutral: `updated_by` remains self-asserted until network deployment adds authenticated identity.
- Neutral: SMB and NFS are explicitly unsupported, so a network filesystem is not a workaround.
