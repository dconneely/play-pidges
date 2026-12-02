# pidges

A local, Git-versioned memory vault that several coding agents share through the
[Model Context Protocol](https://modelcontextprotocol.io/). It runs over stdio and is launched by
each MCP client, so there is no daemon, account or remote service.

> Release candidate `2.0.0-rc.1`. The automated benchmark passes the ranking, leakage, one-shot and
> overlap criteria but fails all four latency checks, and the 14-day dogfood period is outstanding.
> Per the release gate, v2 is not declared shipped. See the
> [benchmark finding](docs/research/0001-does-pidges-beat-rg.md) and the
> [plan](docs/plan/README.md).

It gives agents one memory instead of one per harness:

- a `recall` call returns ranked, scoped snippets with citations rather than raw `rg` lines;
- active memories are the default, so superseded and deprecated records do not leak into answers;
- supersession is atomic and recorded in Git, and Markdown remains the source of truth.

It is a best-effort shared store, **not** a secure system, reliable queue or orchestrator. Do not
store secrets or credentials.

## Install

```sh
cargo build --release
```

The binary is `target/release/pidges` (`pidges.exe` on Windows). Git is required. The default store
is the platform local data directory joined with `pidges`; use `--store` or `PIDGES_STORE` to choose
another. Every MCP client that should share memory must use the same store directory.

For per-client registration, verification and troubleshooting, see the portable skill's
[`references/setup.md`](.agents/skills/pidges/references/setup.md).

## Usage

A minimal client configuration:

```json
{
  "mcpServers": {
    "pidges": {
      "command": "pidges",
      "args": ["--store", "/home/you/.local/share/pidges"]
    }
  }
}
```

Ask the agent to call `remember` for a durable fact and `recall` before a task. The repository ships
a portable agent skill at [`.agents/skills/pidges`](.agents/skills/pidges) that tells agents when to
use the tools and how to write high-signal memories. It does not install itself; copy it to a global
skills directory to use it from every project.

The tool contract, memory model, storage, limits, errors and security model are in the
[specification](docs/spec.md).

## Documentation

See [`DOC-MAP.md`](DOC-MAP.md) for what each document is for and where a given fact belongs. The
shortest route to the rest:

- [specification](docs/spec.md) - what the system does;
- [testing](docs/testing.md) - what is verified, and what deliberately is not;
- [benchmark finding](docs/research/0001-does-pidges-beat-rg.md) - the measured result;
- [decision records](docs/decisions/README.md) - why the choices were made;
- [plan](docs/plan/README.md) - what is open;
- [changelog](CHANGELOG.md) - what shipped.

## Licence

MIT. See [`LICENCE`](LICENCE).
