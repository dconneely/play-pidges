# Did real use show that `pidges` was worth having?

**Confidence:** medium

## Finding

No. In about a week of real use across three agent harnesses, `pidges` collected four memories from
real work, and the documentation of the repositories they came from was a better home for all four.
Its only advantage over each harness's own memory was that every harness could share it. Plain
Markdown files in Git, which every agent can already read, give the same sharing without a server.
The project was archived rather than developed further.

The trial ended before the 14 days the dogfood gate in [`../testing.md`](../testing.md) requires,
because its stop rule had already been met: far fewer than about 20 useful memories had accumulated,
and there was no evidence that agents called `recall`.

## Evidence

- Setup: the server and the portable skill were registered with Claude Code, OpenCode and
  Antigravity, and the global agent instructions told agents when to call `recall` and `remember`.
- The vault, read through `list` and `get` on 11 December 2026, held 19 records in four collections:
  18 active and 1 superseded.
- 14 of the active memories were in `global`, all written within five minutes on 5 December 2026.
  They were a one-off import of the owner's preferences and working rules, most of which the global
  agent instructions already stated.
- 4 memories came from real work, written between 9 and 11 December 2026 in two other repositories:
  three gotchas and facts about emulated games, and one about Windows OpenSSH. Their `updated_by`
  labels name OpenCode with two models, an OpenCode delegate agent, and Claude Code. The labels are
  self-asserted, so the attribution is indicative.
- When the trial ended, all four were moved into their repositories' documentation. The OpenSSH
  memory was already largely recorded there, and one of the game memories partly.
- `recall` calls were not recorded: the server keeps no access log. Whether a recalled memory ever
  changed an agent's work is unknown.
- Claude Code keeps its own memory for each project and loads its index into every session. A
  `pidges` memory is read only if the agent follows an instruction to call `recall`.

The record counts and dates were read directly from the vault. That the memories had little value is
a judgement from one user's week of use, which is why the confidence is medium.

## Dead ends

- **Seeding the vault from existing instructions.** It produced most of the memories but no evidence
  of use, and it duplicated the global agent instructions.
- **Counting memories as the measure of use.** Writes were visible; reads were not. Without a record
  of `recall` calls and results, the gate's "evidence that recall is called" could not be met.

## Open questions

- Would sharing between harnesses matter to someone who regularly works in more than one on the same
  task? A record of `recall` calls and of the memories each one returned would settle it.
