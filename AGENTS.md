# Agents

## Documentation

Read `DOC-MAP.md` first; it says where each fact belongs.

- `docs/quirks.md` - deliberate deviations. **Never "fix" these.**

Before you edit:

- Change the specification only to match behaviour, and tell the owner. Purpose and scope aren't
  yours to revise.
- Log each user-visible change in `CHANGELOG.md`, under `## Unreleased`, as you make it.
- You may create a decision record as `proposed`, copying `docs/decisions/0000-template.md` rather
  than an existing record, and change a `proposed` one. **Accepting, rejecting, reopening
  (`accepted` to `proposed`), deprecating and deleting a record each need the owner's explicit
  permission, asked for first; being told one was agreed or settled is not that permission.
  Changing any word of an accepted record, a path included, means reopening it.** This is
  absolute.
- On accepting, set `decision-makers` and `date`, then commit. Undo a rejected change to a reopened
  record by restoring its accepted version.
- After creating or changing a record, run `sh tools/doc-kit-index-decisions.sh` to regenerate the
  decisions index.
- Run `prek install` once after cloning, and `prek run --all-files` before committing. The doc-kit
  hooks check the map, decision records, research notes and plan.
- Delete finished plan entries; don't mark them done.
- Adding a document means updating `DOC-MAP.md` in the same commit.
