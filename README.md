# CheapHand

A lean coding agent for the terminal, written in [Blood](https://github.com/anomalyco/blood). It runs on the Copilot SDK's own runtime, with your GitHub Copilot account or a model provider of your own, and follows [FreeHand](https://github.com/microsoft/freehand) in telling the model little and leaving it to work:

- **Two tools.** `bash`, and `agent` to hand a task to a sub-agent, plus the tools of the MCP servers you add.
- **A short prompt.** About 200 words. A first request takes about 450 tokens, where the same runtime with Copilot's own prompt and 20 tools takes about 11,000.
- **The model minds its own context.** The conversation is a file it can edit, and after each command it sees what the context costs.
- **The rest is there.** Sessions you can resume, approvals, steering while it works, sub-agents, skills, plugins, hooks, MCP, pictures, instructions files, compaction, model choice.

The agent runs in a small local server. The terminal UI talks to it over RPC, and a desktop app can do the same: see [docs/rpc.md](docs/rpc.md).

**There is no sandbox.** Commands run as you. CheapHand asks before each one, unless you turn that off with `--yolo` or `/yolo`.

## Build and run

You need Linux or macOS (15 or newer on Apple silicon is what the checks run on), Clang 16 or newer, npm for the setup step, and Blood 0.0.22:

```sh
curl -fsSLO https://github.com/anomalyco/blood/raw/HEAD/tools/install/install.sh
sh install.sh --version 0.0.22
export PATH="$HOME/.blood/bin:$PATH"
```

Then, in this repository:

```sh
blood pkg fetch     # Blood's own packages, once
blood build cheaphand.cli.main -o cheaphand
./cheaphand setup     # fetches the Copilot runtime (about 250 MB) into ~/.cheaphand; the first start offers it too
```

There is nothing to sign in to if this machine already has a GitHub sign-in: a token in `COPILOT_GITHUB_TOKEN`, `GH_TOKEN` or `GITHUB_TOKEN`, the Copilot CLI's, or the GitHub CLI's (`gh auth login`), looked for in that order. A `GH_TOKEN` or `GITHUB_TOKEN` that Copilot doesn't take is passed over. If none is found, `/login` or `cheaphand login` signs you in with a code. The account needs Copilot.

You can also run `gh auth login` in another shell while CheapHand is open: your next message uses it, with no restart. Only a session that is signed in already keeps its account, so to change to another one with `gh`, quit and start `cheaphand -c`.

Put `cheaphand` on your `PATH` and start it in a project:

```sh
cheaphand                             # talk to it
cheaphand "why does the build fail?"  # with a first message
cheaphand -c                          # go on with the last session here
cheaphand -p "add a test for parse()" --yolo   # one task, with the answer on standard output
```

`cheaphand models` lists the names `-m` and the settings take, and `cheaphand --help` the rest. If something doesn't work, `cheaphand doctor` says what is missing and what to do about it, and prints what a bug report needs, without keys. `cheaphand completions bash` (or `zsh`, `fish`) writes completions for your shell.

To update, pull, build again and run `cheaphand setup`. To remove it, run `cheaphand stop` and delete `~/.cheaphand` and the program; a sign-in made with `/login` is the Copilot runtime's, in the system's keychain or `~/.copilot`.

## In the terminal

| | |
|---|---|
| Enter, Shift-Enter or Ctrl-J | Send, new line |
| Esc | Stop the model |
| Typing while it works | Steers it: the message arrives at its next step |
| `y`, `a`, `n` | Run a command, run it and stop asking for that tool in this session, refuse. Words instead refuse it and say why |
| `!make`, `!!make` | Run a command yourself, and show it to the model or not |
| Drag | Select text and copy it. Hold the pointer at the top or bottom to go on past the edge |
| Click | Open or fold a command, its output, a sub-agent or a thought; pick from a list; answer a question |
| Tab, Shift-Tab | Go from block to block. Enter opens or folds the block, Ctrl-Y copies it |
| `/copy`, Ctrl-Y | Copy the last answer. `/copy code`, `/copy output` and `/copy command` take a part |
| `/find WORDS`, Ctrl-F | Go to where the conversation says it, the last place first |
| Ctrl-O | Show all output and thinking in full, or fold it all |
| Wheel, PgUp, PgDn, End | Scroll, and go back to the bottom. The line above the message says when there is new text below |
| `@` | Pick one of the project's files. A picture named this way is sent along. Dropping the file on the terminal writes this for you |
| Ctrl-C twice, Ctrl-D | End the session and leave |
| `/` | Commands: [all of them](docs/commands.md), and in which situations each was tried |

`/detach` leaves while the model goes on. `cheaphand -c` comes back to it.

A click answers a question only where the button goes down and up on that answer, and only once the question has been there for a moment, so the end of a drag or a click meant for something else approves nothing.

**Copying** works over SSH and in tmux. Inside tmux the text goes to tmux's buffer and from there to your terminal. Otherwise it goes to `pbcopy`, `wl-copy`, `xclip` or `xsel` on this machine, or else through the terminal (OSC 52), which some terminals allow only after a change in their settings (iTerm2 does) and Apple's Terminal doesn't know. The terminal's own selection still works with Shift held (Option on macOS). Tested in tmux 3.4 on Linux and by reading what is sent to a bare terminal; other terminals and macOS are untested.

## Going back, branching off and summing up

- **`/rewind`** goes back to before one of your messages: the conversation, the files, or both. It first shows what would happen to the files. The conversation goes on in a copy, so the one you left is still in `/resume`, and the next `/rewind` offers to take the rewind back, files included.
- **`/undo`** puts back the files that the last turn changed and keeps the conversation. **`/diff`** shows what it changed; so does a click on the line under each turn.
- **`/fork`** goes on in a copy, from here or from an earlier message. Both work on the same files.
- **`/compact WHAT TO KEEP`** summarizes the conversation to free up context. A click shows the summary, and you can still rewind to before it.
- `/rename` names a session, and `/export` writes it to a Markdown file.

Your own changes are safe: a file that changed outside the model's turns is marked, and stays as it is unless you pick the choice that includes it. If a file changes between the list and your choice, nothing is touched. Changes you make while the model works count as the turn's, because nothing tells them apart.

A rewind doesn't cover files Git ignores, repositories inside the project, files over 10 MB, other folders, or what a command did elsewhere, such as a push or a database. The copies are in a Git repository of CheapHand's own under `~/.cheaphand/snapshots`, so yours isn't touched. The model's `bash` waits until they are made; a tool of an MCP server or of the runtime doesn't, so what it changes in the first tenth of a second may be missed. They last one to two months. `"snapshots": false` turns them off.

## Notifications

When a turn is done, a question waits or something fails while the terminal isn't in front, CheapHand tells you which project and what. Inside [cmux](https://cmux.com) it runs `cmux notify`; elsewhere it sends the terminal's own sequence: OSC 99 for kitty, OSC 777 for Ghostty, WezTerm, foot, urxvt and cmux without its command, OSC 9 for iTerm2 and others. tmux passes it on only with `set -g allow-passthrough on`. `notify` in the settings is `away`, `always` or `off`, `notify_on` picks from `done`, `question` and `error`, and `notify_command` runs a command of yours, with `CHEAPHAND_EVENT`, `_TITLE`, `_BODY`, `_CWD` and `_SESSION` in its environment.

This was checked by the bytes that are sent and with a stand-in for `cmux`, not in cmux itself.

## Sub-agents

The model can hand a task to a sub-agent, which has a context of its own and reports back, so a long search costs the conversation only its result. Up to six work at once. A sub-agent has only `bash`, starts none itself, and its commands go through the same approvals, hooks and limits as the model's own. What it does shows under its task, and a click opens it.

Named sub-agents are Markdown files with a `name`, a `description`, perhaps a `model`, and their instructions as the text. They are found in `~/.cheaphand/agents`, `~/.copilot/agents`, and in a project's `.cheaphand/agents`, `.github/agents` and `.claude/agents`. `"agents": false` in the settings takes the `agent` tool away.

## Skills, MCP and instructions

- **Skills** are folders with a `SKILL.md` that has a `name` and a `description`. The model is told one line for each and reads the file when a task calls for it; `/NAME` runs one. They are found in `~/.cheaphand/skills`, `~/.agents/skills`, `~/.copilot/skills`, and in a project's `.agents/skills`, `.github/skills`, `.claude/skills` and `.cheaphand/skills`.
- **MCP servers** come from `mcp_servers` in the settings, and from a project's `.mcp.json`, `.github/mcp.json` and `.vscode/mcp.json`. `${NAME}` in them is read from the environment.
- **Instructions** are `AGENTS.md` (or `CLAUDE.md`) from the repository's root down to the folder you are in, `.github/copilot-instructions.md`, and `~/.cheaphand/AGENTS.md`.

- **Commands** are Markdown files whose text is sent when you type `/NAME`. `$ARGUMENTS` and `$1` to `$9` in it stand for what follows. They are found in `~/.cheaphand/commands`, and in a project's `.cheaphand/commands`, `.github/prompts` and `.claude/commands`. The model isn't told of them.
- **Hooks** run a program at certain moments, such as before each command, which they can refuse. They are JSON files in [Copilot CLI's format](https://docs.github.com/en/copilot/reference/hooks-configuration), in `~/.cheaphand/hooks` and in a project's `.cheaphand/hooks` and `.github/hooks`.

What a project brings is loaded only once you trust it, with `/trust` or `--trust`, because it can start programs and tell the model what to do.

## Plugins

A plugin is a folder with any of the above, in the format of Copilot CLI and Claude Code: a `plugin.json`, and `skills/`, `agents/`, `commands/`, `hooks.json` and `.mcp.json` beside it.

```sh
cheaphand plugin add ./my-plugin      # or OWNER/REPO, or a git address
cheaphand plugins                     # what is there, and what each brings
cheaphand plugin remove my-plugin
```

They live in `~/.cheaphand/plugins`. `plugins` in the settings names more folders, and a trusted project's `.cheaphand/plugins` count too. A plugin's hooks and MCP servers run programs as you, so add only what you trust. Its language servers and extensions aren't used, and there are no marketplaces.

## Settings

`/settings` shows them all and changes them, with the keys or the mouse. When you pick a model with `/model`, it asks whether that is for this session or the default for new ones too; `/model NAME default` says so at once, and `/effort` works the same way. In a shell:

```sh
cheaphand config                 # every setting, its value and what it is for
cheaphand config model NAME      # the default model
cheaphand config effort default  # back to what it was
```

They are in `~/.cheaphand/config.json`, all optional. Lines you add yourself stay, and a file with a mistake is named and left alone:

```json
{
  "model": "NAME",
  "effort": "high",
  "yolo": false,
  "bash_timeout": 120,
  "output_limit": 30000,
  "compact": true,
  "snapshots": true,
  "notify": "away",
  "theme": "auto",
  "tools": [],
  "skill_dirs": ["~/work/skills"],
  "plugins": ["~/work/my-plugin"],
  "agents": true,
  "mcp_servers": {
    "docs": {"url": "https://example.com/mcp", "headers": {"Authorization": "Bearer ${DOCS_TOKEN}"}},
    "db": {"command": "db-mcp", "args": ["--read-only"]}
  },
  "provider": {"type": "openai", "base_url": "https://example.com/v1", "wire_api": "completions", "api_key_env": "EXAMPLE_KEY"},
  "prompt_file": "~/my-prompt.md"
}
```

- `tools` adds tools of the Copilot runtime by name, such as `web_fetch`.
- `yolo` never asks before a command. There is no sandbox, so the model can then change or delete anything you can.
- `provider` uses a model provider with your own key in place of GitHub Copilot. Name the `model` too, and in `models` of the provider the ones `/model` should offer.
- `CHEAPHAND_HOME` moves the folder, and `CHEAPHAND_RUNTIME` names another `copilot-runtime`.

## How it is built

| Package | |
|---|---|
| `copilot/` | A client of the Copilot SDK's protocol: JSON-RPC with the `copilot-runtime` program |
| `runtime/` | The agent: configuration, prompt, skills, plugins, MCP, `bash`, sub-agents, approvals, sessions, the editable context. No user interface |
| `server/` | Offers the runtime over a local socket, with a Blood client |
| `tui/` | The terminal UI, a client of the server |
| `cli/` | The `cheaphand` program |
| `e2e/` | Whole tasks through the built program and the real Copilot runtime, against a scripted model |

There is no Copilot SDK for Blood. The official SDKs are clients of one native program, `copilot-runtime`, which holds the model connection, sign-in, sessions and MCP; `copilot/` speaks the same protocol to it. So the runtime has to be installed, and its version is pinned (2.0.16, protocol 4) in `runtime/engine.blood`.

When the model edits its context, CheapHand stops the turn, replaces the session's history with the edited one and lets the model go on. A provider's private reasoning and the pictures from before the edit are lost then.

```sh
blood check && blood lint
blood test copilot runtime server tui cli
blood build --dev cheaphand.e2e.main -o /tmp/e2e
/tmp/e2e ./cheaphand ~/.cheaphand/runtime/node_modules/@microsoft/copilot-sdk-linux-x64/prebuilds/linux-x64/copilot-runtime
```

The checks need no account and no network.

## What it leaves out

Built-in web search and file tools (some can be turned on with `tools`), undo of file changes, plugin marketplaces, pasting a picture from the clipboard (drop or name the file), a sandbox, sign-in to MCP servers with OAuth (use a token in `headers`), and Windows.

`tools/release.sh` builds and packs a release for the machine it runs on, into `dist/`. It publishes nothing.

## License

[MIT](LICENSE). [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) names what comes from others. The Copilot runtime that `cheaphand setup` downloads is a separate program from GitHub, with its own license.
