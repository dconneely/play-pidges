## Shared memory (pidges)

When the pidges MCP tools are available:

- At the start of a non-trivial task, call `recall` with collection `repo-<name>`, the task's important
  terms, and `limit: 10`.
- Before changing unfamiliar code, call `recall` with the subsystem, tool or error text. Use
  `kinds: ["gotcha"]` for failure modes.
- After resolving a non-obvious issue, call `remember` once with a stable key, a specific subject,
  the symptom, cause, action and sources. Use `global` only for machine-wide knowledge.
- Use `supersedes` and `supersedes_expected_revision` instead of creating near-duplicates.
- Use `forget` in `deprecate` mode with a reason when a memory becomes obsolete.
- Do not store secrets, credentials, transient task state or branch-specific documentation.
- If the pidges tools are missing, read the `pidges` skill's `references/setup.md` and ask before
  changing global configuration.
