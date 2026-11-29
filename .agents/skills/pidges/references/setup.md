# Installing and configuring pidges

`pidges` is a local stdio MCP server. Every client that should share memory must launch the same
binary against the same store directory.

This reference covers a Windows installation. The same pattern applies on macOS and Linux with the
platform's executable path and data directory.

## 1. Build and install

From the repository:

```powershell
cargo build --release
$install = "$env:LOCALAPPDATA\Programs\pidges"
$store = "$env:LOCALAPPDATA\pidges"
New-Item -ItemType Directory -Force $install | Out-Null
New-Item -ItemType Directory -Force $store | Out-Null
Copy-Item "target\release\pidges.exe" "$install\pidges.exe" -Force
& "$install\pidges.exe" --store $store --print-store
```

The last command should print the store path.

Git is required. There is no `--no-git` mode.

## 2. Register the MCP server

Use one shared store for every agent. On this machine the recommended values are:

```text
binary: C:\Users\<you>\AppData\Local\Programs\pidges\pidges.exe
store:  C:\Users\<you>\AppData\Local\pidges
```

### Claude Code

```powershell
claude mcp add --scope user pidges -- `
  "$env:LOCALAPPDATA\Programs\pidges\pidges.exe" `
  --store "$env:LOCALAPPDATA\pidges"
```

Verify:

```powershell
claude mcp list
claude mcp get pidges
```

### OpenCode

```powershell
opencode mcp add pidges --global -- `
  "$env:LOCALAPPDATA\Programs\pidges\pidges.exe" `
  --store "$env:LOCALAPPDATA\pidges"
```

Verify:

```powershell
opencode mcp list
```

The global configuration is `~/.config/opencode/opencode.json(c)`. OpenCode reloads it without a
restart.

### Antigravity

Edit `~/.gemini/config/mcp_config.json` and add a `pidges` entry:

```json
{
  "mcpServers": {
    "pidges": {
      "command": "C:/Users/<you>/AppData/Local/Programs/pidges/pidges.exe",
      "args": [
        "--store",
        "C:/Users/<you>/AppData/Local/pidges"
      ]
    }
  }
}
```

Inspect active servers under **Additional Options (...) > MCP Servers**.

### Claude Desktop

Claude Desktop is not installed on this machine. If it is installed later, use
`%APPDATA%\Claude\claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "pidges": {
      "command": "C:\\Users\\<you>\\AppData\\Local\\Programs\\pidges\\pidges.exe",
      "args": [
        "--store",
        "C:\\Users\\<you>\\AppData\\Local\\pidges"
      ]
    }
  }
}
```

### Codex

Codex is not installed on this machine. If it is installed later, add to `~/.codex/config.toml`:

```toml
[mcp_servers.pidges]
command = "C:/Users/<you>/AppData/Local/Programs/pidges/pidges.exe"
args = ["--store", "C:/Users/<you>/AppData/Local/pidges"]
```

## 3. Install the skill

The skill source is in the repository at `.agents/skills/pidges`.

OpenCode discovers it automatically when working in this repository. To use it from every project,
copy it to a global skills directory:

```powershell
$source = "<repo-root>\.agents\skills\pidges"
New-Item -ItemType Directory -Force "$env:USERPROFILE\.agents\skills" | Out-Null
Copy-Item $source "$env:USERPROFILE\.agents\skills\pidges" -Recurse -Force
```

Claude Code reads `~/.claude/skills`:

```powershell
New-Item -ItemType Directory -Force "$env:USERPROFILE\.claude\skills" | Out-Null
Copy-Item $source "$env:USERPROFILE\.claude\skills\pidges" -Recurse -Force
```

OpenCode can also use `~/.config/opencode/skills/pidges`. The `~/.agents/skills` compatibility path is
usually enough.

## 4. Add the global instruction

A skill is only loaded when the agent decides it is relevant. Add a short always-on rule to the
agent's global instructions so it knows to consider pidges at the start of a task.

For Claude Code, the global file is `~/.claude/CLAUDE.md`, which already imports
`~/.agents/AGENTS.md`. Append the block in [`../assets/AGENTS.md`](../assets/AGENTS.md) to
`~/.agents/AGENTS.md`.

For OpenCode, add the same block to `~/.config/opencode/AGENTS.md` or to the `instructions` array in
`~/.config/opencode/opencode.json`.

Keep the block short. The skill contains the detailed workflow.

## 5. Verify end to end

1. Start a fresh agent session in a repository.
2. Ask the agent to call `remember` for one durable fact, for example the store path or a repository
   gotcha.
3. Start a session in another harness using the same store.
4. Ask it to call `recall` for the same topic.
5. Confirm the record appears with the expected `ref`, subject and sources.

A first useful seed is:

```json
{
  "collection": "global",
  "key": "pidges-shared-store",
  "subject": "All agents share the pidges store at LOCALAPPDATA\\pidges",
  "kind": "fact",
  "body": "Every MCP client must launch pidges with --store C:\\Users\\<you>\\AppData\\Local\\pidges. Git is required and the index is disposable.",
  "tags": ["topic/pidges", "env/windows"],
  "sources": ["path:docs/pidges-v2-design.md"],
  "updated_by": "claude-code"
}
```

## Troubleshooting

- **Tools are not listed:** check `claude mcp list` or `opencode mcp list`; inspect the agent's MCP
  status UI; run the binary manually with `--print-store`.
- **The store contains v1 data:** v2 rejects `dm/`, `ch/`, `kb/` and `.kb.lock`. Use a fresh store.
- **Agents see different memories:** they are using different `--store` paths.
- **`git executable is unavailable`:** install Git and ensure it is on `PATH`.
- **A Markdown file is corrupt:** `recall.corrupt_count` and `list.errors` report it; fix or remove
  the file. The index rebuilds itself.
- **Performance:** `2.0.0-rc.1` is a release candidate. Cold-cache recall and full rebuild are above
  the design targets, so do not treat it as a latency-critical service yet.
