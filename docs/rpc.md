# The local server

`cheaphand serve` is the agent without a front end. The terminal UI is a client of it, and a desktop app or an editor can be one too: everything the UI does goes through the methods below.

- **Address:** the Unix socket `~/.cheaphand/server.sock` (or `$CHEAPHAND_HOME/server.sock`). Only the user who started it can open it (mode `0600`); it never listens on the network. That matters, because whoever can open it can run commands as you.
- **Format:** [JSON-RPC 2.0](https://www.jsonrpc.org/specification), one UTF-8 JSON object per line in both directions, with no batches.
- **Lifetime:** the UI starts a server by itself when none runs, with `cheaphand serve --leave`, which exits five seconds after the last client and session are gone. `cheaphand serve` stays until Ctrl-C or `cheaphand stop`. One folder has one server.
- **Protocol:** version 1, in `server.info`. New events, fields and methods can appear within a version, so ignore what you don't know.

## A session in five lines

```sh
cheaphand serve &
nc -U ~/.cheaphand/server.sock
{"jsonrpc":"2.0","id":1,"method":"session.open","params":{"cwd":"/home/me/project"}}
{"jsonrpc":"2.0","id":2,"method":"session.prompt","params":{"session":"THE ID FROM THE ANSWER","text":"What is in this project?"}}
```

The answer to `session.open` names the session. After it, events come as they happen:

```json
{"jsonrpc":"2.0","id":1,"result":{"session":"3a4088d6-…","joined":false}}
{"jsonrpc":"2.0","method":"event","params":{"session":"3a4088d6-…","event":"ready","model":"…","effort":"","yolo":false,"cwd":"/home/me/project","resumed":false}}
```

A command such as `session.prompt` is answered with `{}` as soon as it is taken. What comes of it arrives as events, and the first of them can come before that answer.

## Server and folders

| Method | Parameters | Result |
|---|---|---|
| `server.info` | | `version`, `build`, `protocol`, `pid`, `sessions` (how many are open) |
| `server.stop` | `force` | `stopped`: without `force` it is `false`, and the server stays, while a session is at work |
| `folder.info` | `cwd` | `root`, `trusted`, `has_files` (whether trust would load anything), `skills` (`name`, `description`, `path`), `agents` and `commands` (`name`, `description`), `plugins` (what each `brings`), `mcp_servers` (names), `notes` (what could not be loaded) |
| `folder.trust` | `cwd` | the same, after trusting the folder. Sessions opened from then on load its instructions, skills and MCP servers |

## Sessions

Any number of sessions can be open, each with its own runtime process. A client may have several, and several clients may watch one.

| Method | Parameters | Result |
|---|---|---|
| `session.list` | `cwd` (optional) | `sessions`, latest first: `id`, `cwd`, `title`, `model`, `used` (milliseconds of Unix time), `open`, `working` |
| `session.open` | `cwd`, or `resume` with a session's id. Optional: `model`, `effort`, `yolo`, `env` | `session`, `joined` |
| `session.leave` | `session` | Stops this client's events. A session nobody watches finishes its turn and is then closed |
| `session.close` | `session` | Stops its work and closes it for everybody |

- `resume` takes up a saved session, with its earlier messages as events before `ready`. If it is open already the client joins it (`joined` is `true`) and gets everything that happened there so far, a question that waits included.
- `env` is an object of environment variables for the session's commands. Without it they get the server's own, which is seldom what a user expects.
- Closing the connection leaves every session it watched.

Commands all take `session`:

| Method | Parameters | What it does |
|---|---|---|
| `session.prompt` | `text` | Sends a message. While the model works, it reaches the model at its next step. A picture named as `@PATH` in it (`@"PATH"` with spaces) is sent along |
| `session.run` | `name`, `args` | Sends the message that a command of `folder.info` stands for |
| `session.answer` | `id`, `decision` (`once`, `always`, `deny`), `feedback` | Answers a `permission` event. `feedback` goes to the model with a refusal |
| `session.abort` | | Stops the turn and every command it runs |
| `session.shell` | `command`, `share` | Runs a command for the user. With `share` the model gets it and its output with the next message |
| `session.models` | | Asks for a `models` event |
| `session.model` | `id`, `effort` (optional) | Changes the model |
| `session.yolo` | `on` | Runs tool calls without asking, or asks again |
| `session.compact` | | Has the runtime summarize the conversation |
| `session.login` | | Signs in to GitHub Copilot: a `device` event, then `signed_in` |

## Events

Each is a notification `event`, whose `params` have `session` and `event`, the name, besides these fields:

| Event | Fields | |
|---|---|---|
| `ready` | `model`, `effort`, `yolo`, `cwd`, `resumed` | The session takes messages |
| `user` | `text` | A message was sent, by any client |
| `busy`, `idle` | `aborted` (of `idle`) | The model's turn begins and ends |
| `delta`, `thinking` | `text` | Pieces of the answer and of the model's reasoning |
| `answer` | `text` | The whole message that the `delta`s before it made |
| `tool_start` | `id`, `tool`, `args` | A tool call; for `bash`, `args` is the command. The tool `!` is the user's own command |
| `tool_output` | `id`, `text` | A piece of its output |
| `tool_end` | `id`, `ok`, `output`, `ms` | Its result, whole, in place of the pieces |
| `permission` | `id`, `call`, `tool`, `detail` | The turn waits for `session.answer` with this `id`. `call` is the tool call's id |
| `settled` | `id`, `allowed` | That question is answered, perhaps by another client |
| `usage` | `context`, `limit`, `input`, `output`, `cached` | Tokens in the context now, the most it can hold, and this session's totals |
| `title` | `text` | |
| `models` | `list` of `id`, `name`, `context`, `efforts` | |
| `model_changed` | `id`, `effort` | |
| `yolo` | `on` | |
| `context_edited` | `before`, `after` | The model edited its own context; tokens, estimated |
| `compacted` | `before`, `after` | |
| `device` | `url`, `code` | Where to sign in, and the code to enter there |
| `signed_in` | `login` | |
| `note`, `error` | `text` | For the user to read |
| `stopped` | | The session is closed |

**Sub-agents.** An event with a field `agent` is a sub-agent's: `tool_start`, `permission` and the rest mean the same, one level down. `agent` is the `id` of the `tool_start` with the tool `agent` that began it, so a front end can show its work there. Its questions are answered with `session.answer` like any other. The output of its commands isn't replayed to a client that joins later.

## Errors

`code` is JSON-RPC's: `-32700` for a line that isn't JSON, `-32601` for an unknown method, `-32602` for bad parameters, and `1` for anything else, with a `message` a user can read.

In Blood, the package `cheaphand.server` has a client: `reach` connects and starts a server if need be, `send` and `receive` move frames.
