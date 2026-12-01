---
status: "accepted"
date: 2026-12-01
decision-makers: David Conneely
---

# 2. What is pidges responsible for, and what is deliberately outside it?

## Context and Problem Statement

`pidges` began as a messaging and knowledge-base server. The v2 redesign asks what one local service
should own for agents that already run inside a harness. Herdr already owns live coordination:
prompting, wake-ups, pane and agent identity, approvals and orchestration. The risk is a service
that grows into a second control plane, a task board, a document search engine and a graph database
at once, and does none of them well.

What was not known when the redesign started: whether agents would call a memory tool often enough
to make a vault worth running. That question belongs to the dogfood gate, not to this record.

## Considered Options

- A messaging and live-coordination service, continuing the v1 direction
- A shared memory vault and data plane (chosen)
- A durable task, claim and lease board
- A repository-document search engine
- An event-sourced knowledge graph

## Decision Outcome

Chosen option: "A shared memory vault and data plane", because durable cross-session memory is the
gap Herdr does not fill, and the other options need a different storage model, a different identity
model, or both.

The messaging and task options need live identity and orchestration that Herdr owns. The
document-search option competes with `rg` and needs branch-aware indexing. The graph option needs a
schema that LLM output does not reliably populate, and its maintenance cost collapses under dangling
edges.

Document indexing and embeddings are separate decisions: ADR-0003 and ADR-0004.

### Consequences

- Good, because the service has one job and five tools, so its contract stays small.
- Good, because Herdr can wake an agent with a content-free hint and let it decide what to recall.
- Good, because a plain Git folder remains the documented simpler alternative for one agent in one
  repository.
- Bad, because users who want chat, task claims or presence must use another system.
- Bad, because features that look adjacent - document indexing, task boards, graphs - are refused
  rather than absorbed.
- Neutral: the v1 `post`, `read`, `wait`, `put` and `delete` tools and their message streams are
  removed.
