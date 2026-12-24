# CheapHand

A lean coding agent for the terminal, written in [Blood](https://github.com/anomalyco/blood). It runs on the Copilot SDK's own runtime, with your GitHub Copilot account or a model provider of your own, and follows [FreeHand](https://github.com/microsoft/freehand) in telling the model little and leaving it to work:

- **One tool.** `bash`, plus the tools of the MCP servers you add.
- **A short prompt.** About 200 words. A first request takes about 400 tokens, where the same runtime with Copilot's own prompt and 20 tools takes about 11,000.
- **The model minds its own context.** The conversation is a file it can edit, and after each command it sees what the context costs.
- **The rest is there.** Sessions you can resume, approvals, steering while it works, skills, MCP, instructions files, compaction, model choice.

The agent runs in a small local server. The terminal UI talks to it over RPC, and a desktop app can do the same: see [docs/rpc.md](docs/rpc.md).

**There is no sandbox.** Commands run as you. CheapHand asks before each one, unless you turn that off with `--yolo` or `/yolo`.

## Build and run

You need Linux or macOS, Clang 16 or newer, npm for the setup step, and Blood 0.0.22:

```sh
curl -fsSLO https://github.com/anomalyco/blood/raw/HEAD/tools/install/install.sh
sh install.sh --version 0.0.22
export PATH="$HOME/.blood/bin:$PATH"
```

Then, in this repository:

```sh
blood build cheaphand.cli.main -o cheaphand
./cheaphand setup     # fetches the Copilot runtime (about 250 MB) into ~/.cheaphand
./cheaphand login     # signs in to GitHub Copilot with a code
```

Put `cheaphand` on your `PATH` and start it in a project:

```sh
cheaphand                             # talk to it
cheaphand "why does the build fail?"  # with a first message
cheaphand -c                          # go on with the last session here
cheaphand -p "add a test for parse()" --yolo   # one task, with the answer on standard output
```

`cheaphand models` lists the names `-m` and the settings take, and `cheaphand --help` the rest.

## In the terminal

| | |
|---|---|
| Enter, Shift-Enter or Ctrl-J | Send, new line |
| Esc | Stop the model |
| Typing while it works | Steers it: the message arrives at its next step |
| `y`, `a`, `n` | Run a command, run it and stop asking for that tool in this session, refuse. Words instead refuse it and say why |
| `!make`, `!!make` | Run a command yourself, and show it to the model or not |
| Ctrl-O | Show output and thinking in full |
| PgUp, PgDn, wheel | Scroll. Hold Shift (Option on macOS) to select text |
| Ctrl-C twice, Ctrl-D | End the session and leave |
| `/` | Commands: `/model`, `/new`, `/resume`, `/compact`, `/skills`, `/mcp`, `/trust`, `/yolo`, `/usage`, `/login`, `/detach`, `/quit` |

`/detach` leaves while the model goes on. `cheaphand -c` comes back to it.

## Skills, MCP and instructions

- **Skills** are folders with a `SKILL.md` that has a `name` and a `description`. The model is told one line for each and reads the file when a task calls for it; `/NAME` runs one. They are found in `~/.cheaphand/skills`, `~/.agents/skills`, `~/.copilot/skills`, and in a project's `.agents/skills`, `.github/skills`, `.claude/skills` and `.cheaphand/skills`.
- **MCP servers** come from `mcp_servers` in the settings, and from a project's `.mcp.json`, `.github/mcp.json` and `.vscode/mcp.json`. `${NAME}` in them is read from the environment.
- **Instructions** are `AGENTS.md` (or `CLAUDE.md`) from the repository's root down to the folder you are in, `.github/copilot-instructions.md`, and `~/.cheaphand/AGENTS.md`.

What a project brings is loaded only once you trust it, with `/trust` or `--trust`, because it can start programs and tell the model what to do.

## Settings

`~/.cheaphand/config.json`, all optional:

```json
{
  "model": "NAME",
  "effort": "high",
  "yolo": false,
  "bash_timeout": 120,
  "output_limit": 30000,
  "compact": true,
  "tools": [],
  "skill_dirs": ["~/work/skills"],
  "mcp_servers": {
    "docs": {"url": "https://example.com/mcp", "headers": {"Authorization": "Bearer ${DOCS_TOKEN}"}},
    "db": {"command": "db-mcp", "args": ["--read-only"]}
  },
  "provider": {"type": "openai", "base_url": "https://example.com/v1", "wire_api": "completions", "api_key_env": "EXAMPLE_KEY"},
  "prompt_file": "~/my-prompt.md"
}
```

- `tools` adds tools of the Copilot runtime by name, such as `web_fetch`.
- `provider` uses a model provider with your own key in place of GitHub Copilot. Name the `model` too.
- `CHEAPHAND_HOME` moves the folder, and `CHEAPHAND_RUNTIME` names another `copilot-runtime`.

## How it is built

| Package | |
|---|---|
| `copilot/` | A client of the Copilot SDK's protocol: JSON-RPC with the `copilot-runtime` program |
| `runtime/` | The agent: configuration, prompt, skills, MCP, `bash`, approvals, sessions, the editable context. No user interface |
| `server/` | Offers the runtime over a local socket, with a Blood client |
| `tui/` | The terminal UI, a client of the server |
| `cli/` | The `cheaphand` program |
| `e2e/` | Whole tasks through the built program and the real Copilot runtime, against a scripted model |

There is no Copilot SDK for Blood. The official SDKs are clients of one native program, `copilot-runtime`, which holds the model connection, sign-in, sessions and MCP; `copilot/` speaks the same protocol to it. So the runtime has to be installed, and its version is pinned (2.0.16, protocol 4) in `runtime/engine.blood`.

When the model edits its context, CheapHand stops the turn, replaces the session's history with the edited one and lets the model go on. A provider's private reasoning from before the edit is lost then.

```sh
blood check && blood lint
blood test copilot runtime server tui cli
blood build --dev cheaphand.e2e.main -o /tmp/e2e
/tmp/e2e ./cheaphand ~/.cheaphand/runtime/node_modules/@microsoft/copilot-sdk-linux-x64/prebuilds/linux-x64/copilot-runtime
```

The checks need no account and no network.

## What it leaves out

Images, sub-agents, built-in web search and file tools (some can be turned on with `tools`), undo of file changes, plugins and hooks, a sandbox, sign-in to MCP servers with OAuth (use a token in `headers`), and Windows.
