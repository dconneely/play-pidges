# pidges

An experiment, now archived, to test whether coding agents benefit from a shared memory vault. The
experiment showed that the idea had very limited value.

`pidges` is a local, Git-versioned memory vault that several coding agents share through the
[Model Context Protocol](https://modelcontextprotocol.io/) (MCP). Each MCP client launches it over
stdio. Agents store facts, decisions and gotchas with `remember`, and retrieve ranked, scoped
snippets with `recall`.

## Result

- **Benchmark.** On a synthetic 200-memory corpus, `recall` ranked memories better than three `rg`
  baselines and never returned superseded or deprecated records by default. It failed all four
  latency checks. See the [benchmark finding](docs/research/0001-does-pidges-beat-rg.md).
- **Real use.** In about a week across Claude Code, OpenCode and Antigravity, the vault collected
  four memories from real work, all of which belonged in their own repositories' documentation. Most
  of the other memories were a one-off import of existing agent instructions. See the
  [trial finding](docs/research/0002-did-real-use-show-pidges-was-worth-having.md).

The vault's only advantage over each harness's own memory was that every harness could share it.
Plain Markdown files in Git, which every agent can already read, give the same sharing without a
server. Further development was not justified.

## Status

The repository is archived. There will be no further development or releases. The last version,
`2.0.0-rc.1`, was never declared shipped, and the [plan](docs/plan/README.md) is empty.

## Running the code

```sh
cargo build --release
```

The binary is `target/release/pidges` (`pidges.exe` on Windows). Git is required. Registering it
with an MCP client is described in the portable skill's
[`references/setup.md`](.agents/skills/pidges/references/setup.md), and the checks are listed in
[testing](docs/testing.md).

It is a best-effort shared store, **not** a secure system. Do not store secrets or credentials.

## Documentation

See [`DOC-MAP.md`](DOC-MAP.md) for what each document is for. The shortest route to the rest:

- [specification](docs/spec.md) - what the system does;
- [testing](docs/testing.md) - what is verified, and what deliberately is not;
- [research](docs/research/) - the benchmark and trial findings;
- [decision records](docs/decisions/README.md) - why the choices were made;
- [changelog](CHANGELOG.md) - what was released.

## Licence

MIT. See [`LICENCE`](LICENCE).
