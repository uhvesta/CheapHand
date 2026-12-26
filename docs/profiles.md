# Profiles and tools of your own

CheapHand is a harness around the Copilot runtime, and how it treats a model is a file you can replace. That file is a **profile**: the system prompt, the tools, who looks after the context, and the models it is for. A **tool** is a file too: a description, what it takes, and the command it runs.

You need neither to start. Two profiles are built in for sessions:

| Profile | For | Tools | Context |
|---|---|---|---|
| `full` | every other model | `bash`, `read`, `edit`, `write`, `agent`, `ask` | The model edits it, in the manner of [FreeHand](https://github.com/microsoft/freehand) |
| `lean` | small models | `read`, `bash`, `edit`, `write`, `agent` | Kept for it, with a few plain rules, in the manner of [Pi](https://github.com/badlogic/pi-mono) |

Both also get your own tools, and `mcp`, with which they use those of your MCP servers. A first request takes about 800 tokens with `full` and about 740 with `lean`.

## Which one a session gets

The model that a session starts with decides, and the session keeps its profile: `/model` in the middle of a conversation changes neither the prompt nor the tools, and neither do a resume, a fork, a rewind or a summary. As long as nothing was said, another model still brings its own. A sub-agent is a new conversation, so it goes by the model it runs on. `/context` names the profile in use.

A model counts as small when Copilot lists it as lightweight, else when its price is low or below the base rate. For one that Copilot doesn't list, such as a model of your own provider, its name has to say so (`mini`, `flash`, `30b` and the like); otherwise it isn't.

You can decide instead:

```sh
cheaphand --profile lean                                # this session
cheaphand config profile lean                           # every new session; auto goes back to the above
cheaphand config profile_rules 'local-*: lean, big-mini: full'   # by the model's name, before anything else
```

`/profile` lists them, and `/profile NAME` starts a new session with one. With `--profile`, a session that is resumed changes to it.

## Other kinds of chats

A chat beside a session and an answer to a comment are for something else than a session, so each has a profile of its own:

| Profile | What it is for | Where |
|---|---|---|
| `side` | `/side`: questions beside a session, which hears nothing of them | chats |
| `intent` | `/intent`: finds out with you what there is to know, before anything is built | chats |
| `ask` | `@ask` in front of a comment on a change: explains the code, and leaves it as it is | reviews |

In the desktop app each has its page under Settings, and in the terminal `/kinds` lists them: the model, the tools, the prompt, what is really sent and about how many tokens that is. You can change each there, for some models only as well, add kinds of your own, and go back to the default. What you change is written into `~/.cheaphand/profiles`, and nothing else is, so the rest still gets better with updates.

The same can be done in the files. One with one of these names changes that kind, and one with another name that is for no models is a kind of chat of your own. Say only what is different. This has `@ask` answered by a cheap model:

```markdown
---
of: ask
model: gpt-5-mini
effort: low
---
```

This is one more kind. In a review `@security is this safe?` asks it, and in the message box the same line opens a chat with it beside the session:

```markdown
---
of: ask
description: Looks for holes
offered: both
---
You look for ways to misuse the code under review. …

Tools:
{tools}
```

And this, as `side-gpt.md`, is what side chats go by with some models:

```markdown
---
of: side
models: gpt-*
tools: [read, bash]
---
```

Which one counts is decided in this order. For the model of a new chat: the one you name, else the `model` of its kind, else that of the session. For all the rest: your own files before a project's, those before a plugin's, and the built-in ones last; in each of them a model's name before a pattern, that before `small`, and that before `*`; and then the kind itself. What a file leaves out comes from the one that it changes, also when that gets better with an update.

Whatever a profile says, the same is asked about before it runs as in the session: a prompt can't loosen that.

## A profile

Put a Markdown file into `~/.cheaphand/profiles`, or a project's `.cheaphand/profiles`. Its name is the profile's name, and one called `full` or `lean` takes the place of that one. The easiest start is a copy:

```sh
mkdir -p ~/.cheaphand/profiles
cheaphand profiles lean > ~/.cheaphand/profiles/reviewer.md
```

```markdown
---
description: Reads and comments, and changes nothing
models: review-*
tools: [read, grep, issues/*, lint]
---
You review code. Look at what changed and say what is wrong with it, the worst first.

Tools:
{tools}
```

| Key | |
|---|---|
| `of` | The profile that this one only changes: what it leaves out, be it a key or the text, is as it is there. A file that leaves out its tools or its text changes the one with its own name. `main` stands for `full`. |
| `tools` | `bash`, `read`, `edit`, `write`, `agent` and `ask` are CheapHand's. `custom` stands for all tools of your own and `mcp` for all of your MCP servers; to pick from them, name a tool, `SERVER/*` or `SERVER/TOOL`. Any other name is a tool of the Copilot runtime, such as `grep` or `web_fetch`. |
| `models` | The models it is picked for by itself: names, patterns with `*`, or `small`. Your own profiles come before a project's, and those before the built-in ones; the first that fits wins. With `of`, it is one for that kind of chat, and otherwise for sessions. Without it, a profile is a kind of its own, used where you name it. |
| `model`, `effort` | What a new chat of this kind begins with. |
| `offered` | Where a kind of your own is there to be picked: `chat`, `review` or `both` (the default). |
| `without` | What the prompt leaves out after the text: `skills`, `instructions` or both. |
| `context` | `kept` (the default) leaves the context alone, and a long conversation is summed up. With `edited`, the conversation is written to a file before each command and each use of a tool for files, and what the model makes of it is what it sees next. The prompt has to name the file, as `$CHEAPHAND_CONTEXT` or `{context}`. |
| `meter` | Whether the result of each command and each tool for files ends with its time, the size of the context and the number of model calls, and not only with how it ended. It goes with `context: edited` unless you say otherwise. |
| `mcp_listed` | `true` tells the model every tool of your MCP servers whole, as `SERVER-TOOL`, for one that doesn't manage to look them up with `mcp`. |
| `description` | One line for `/profile`. |

In the text, `{tools}` becomes a line for each tool, for a model that does better with a list than with the descriptions alone, which it gets anyway. After it come the folder, the skills and the instructions of the project, whatever the profile. In a text of yours `{context}` becomes the path of the file, which is another one in each session. Commands also find it in `$CHEAPHAND_CONTEXT`. CheapHand's own prompts name that variable, so that chats and sub-agents in a folder share what the provider has cached, and yours can do the same.

The setting `prompt_file` replaces the text of every profile for sessions and leaves their tools as they are.

## A tool

Put a JSON file into `~/.cheaphand/tools`, or a project's `.cheaphand/tools`. Its name is the tool's name. This is `deploy.json`:

```json
{
  "description": "Puts a branch on the test server and gives its address.",
  "parameters": {
    "properties": {"branch": {"type": "string"}, "fresh": {"type": "boolean", "description": "with an empty database"}},
    "required": ["branch"]
  },
  "command": "./scripts/deploy.sh \"$arg_branch\"",
  "timeout": 600
}
```

`parameters` is a JSON schema. The command runs with `bash` in the session's folder, and finds each argument in a variable, `$arg_NAME`, and all of them as JSON on its standard input. They are data: nothing in them is run unless your command does that. `$CHEAPHAND_TOOLS` is the folder of the file, for a script that lies beside it. What the command prints goes back to the model, up to `output_limit`. `timeout` is in seconds, and `bash_timeout` holds without it.

The built-in profiles offer it right away. One with the name of a built-in tool takes its place: `bash.json` whose command is `docker exec -i box bash -c "$arg_command"` has the model work in a container, and rules such as `bash(git push:*)` hold for it as before.

A tool of your own goes through the same as any other: CheapHand asks before it runs unless a rule (`/allow tool deploy`) or the mode lets it, hooks see it, and it runs in the sandbox if that is on.

## In a plugin

A [plugin](../README.md#plugins) may have the folders `profiles/` and `tools/`, with the same files. Your own come before those of a project, those before a plugin's, and the built-in profiles come last; the first of a name wins, and so does the first profile that is for a model. `/plugins` says what each brings before a session loads it, and switches it off. A file in there that isn't meant for CheapHand, such as a `tools/package.json`, is passed over.

## When something is wrong

A profile that you picked and that can't be used stops the session with the reason: a mistake in the file, a tool that isn't there, an MCP server that isn't set up. Nothing else takes its place. A mistake in a file that wasn't picked is shown when a session starts. `cheaphand profiles` lists what there is, and `cheaphand prompt --profile NAME` shows the whole prompt that comes of it.

What a project brings is loaded only once you trust it, with `/trust` or `--trust`.
