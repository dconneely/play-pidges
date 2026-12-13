# Agents

## Documentation

Read `DOC-MAP.md` first; it says where each fact belongs.

- `docs/quirks.md` - deliberate deviations. **Never "fix" these.**

Before you edit:

- Change the specification only to match behaviour, and tell the owner. Purpose and scope aren't
  yours to revise.
- Log each user-visible change in `CHANGELOG.md`, under `## [Unreleased]`, as you make it.
- You may create a decision record as `proposed`, copying `docs/decisions/0000-template.md` rather
  than an existing record, and change a `proposed` one. **Accepting, rejecting, reopening
  (`accepted` to `proposed`), deprecating and deleting a record each need the owner's explicit
  permission, asked for first; being told one was agreed or settled is not that permission. Changing
  any word of an accepted record, a path included, means reopening it.** This is absolute.
- On accepting, set `decision-makers` and `date`, then commit. Undo a rejected change to a reopened
  record by restoring its accepted version.
- Cite records as `ADR-NNNN`, and fix every citation a change makes untrue in the same commit.
- After creating or changing a record, run `sh tools/doc-kit-index-decisions.sh` to regenerate the
  decisions index, if kept.
- Delete finished plan entries; don't mark them done.
- Adding a document means updating `DOC-MAP.md` in the same commit.

## Conventions

- Use UK English spelling and grammar in prose, comments and commit messages. Never in quoted text,
  proper names or identifiers a tool defines.
- Commit subjects follow Conventional Commits, `type: summary` or `type(scope): summary`, starting
  in lower case. The body holds the history: what changed and why, including what was tried and any
  measurements.
- Nothing committed may contain personal information or secrets: no real user names, personal email
  addresses, home-directory paths, machine names, tokens, keys or account IDs, in files, tests,
  examples or commit messages. Use placeholders for machine-specific paths; the owner's handle in
  project URLs and `CODEOWNERS`, the owner's name in a decision record's `decision-makers`, and
  functional addresses the code sets for Git commits are exceptions.
- Keep every change working on Windows, macOS and Linux; CI runs the suite on all three.

## Before committing

- Run `prek install` once after cloning, and `prek run --all-files` before committing. The hooks
  check personal details, secrets, commit subjects, Markdown, spelling, shell scripts, file hygiene,
  the map, decision records, research notes and plan; CI repeats them and scans the whole history
  for secrets.
- Before publishing, run `prek run --stage manual check-pii-files --all-files` and
  `prek run --stage manual check-pii-history`.
- Follow `docs/testing.md`'s "Running them" for the checks a change needs.
- Once the owner has pushed, check CI and fix a failure before anything else.
