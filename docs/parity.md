# Beside Copilot CLI and Claude Code

Everything the documentation of GitHub Copilot CLI (1.0.129) and Claude Code (2.1.358) names was read on December 25, 2026, about 890 entries, and put into these lines. The aim is all that helps with a task, and nothing that only makes the program or its prompt bigger.

## Working on a task

| | Here | How, or why not |
|---|---|---|
| Goal | Yes | `/goal`, `--goal`: a check outside the conversation after each turn, pause, resume, limits by turns and by credits, kept across a resume |
| Autopilot | Yes | `/autopilot`, `--autopilot`, Shift-Tab: goes on until it is done, blocked, at its limit or out of credits. The model says so in a word; it needs no tool for it |
| Plan mode | Yes | `/plan`, `--plan`: what may change something is asked about; the plan is carried out in chat or autopilot, or changed by words. `plan_model` plans with another model |
| Steering, queueing, interrupting | Yes | A message reaches the model at its next step, Ctrl-Q keeps it for the end, Esc stops |
| Questions with choices | Yes | The `ask` tool, for one or several at once, with one answer or a few to pick; `questions: false` takes it away. MCP servers ask with a form of their own (elicitation), whose fields can be words, numbers, yes or no and choices. To decline and to cancel are two answers |
| Side question | Yes | `/btw`, and `/side` for a chat that is kept beside the session. It gets the end of the conversation and the path of the whole of it. Another model for one or, with `side_model`, for all; `/clear` and `/compact` by itself; the earlier ones are kept and found again |
| Intent | Yes | `/intent`: found out in a chat beside the session, made a spec by a skill when the user says so, then pinned: said once, put back word for word after a summary, given to sub-agents |
| Questions on a change | Yes | `@ask WHY` in a comment on a line, in the review of the desktop app or in review-base: another chat with its own model answers in the thread. Prompt, tools and model of each kind of chat, for each model, in the settings, and [kinds of your own](profiles.md#other-kinds-of-chats) |
| Loops and later messages | Yes | `/every`, `/after`, `/schedules`. A model that paces its own loop is `/goal` |
| Review, init | Yes | `/review`, `/init` are messages like any other. More of them are skills to add |
| Handing a change over for review | Yes | A pull request on your machine, in [review-base](https://github.com/uhvesta/knowledge-base) where it is installed, always with the same sections. Your comments there go to the agent, and it answers in the thread |
| Task list tool, thinking keywords, prompt suggestions, recaps | No | Each costs tokens in every request or a model call that nobody asked for. A plan or a file does it when it is needed |
| Fleet, dynamic workflows, agent teams, side agents | No | The model starts up to six sub-agents at once by itself, and those start their own; each is a session in the tree that you can go on with, and other sessions stay independent |

## What runs without asking

| | Here | How, or why not |
|---|---|---|
| Modes: ask, accept edits, judge, everything, never ask | Yes | `ask`, `edits`, `auto`, `all`, `never`; Ctrl-P, `/permissions`, `--permissions`, `--yolo` |
| Allow, ask and deny rules | Yes | For a session, a project or everywhere, in the settings, on the command line and from the question itself. They come first in every mode |
| Read-only commands without a question | Yes | A command line is parsed and compared with a list of commands and options that only read; anything else is asked about |
| Folders outside the project, `/add-dir` | Yes | Writing there is asked about |
| Answer with a reason, edit the rule | Yes | Words refuse and say why |
| Folder trust | Yes | Nothing a project brings is loaded before `/trust` |
| Sandbox | Yes | `sandbox`, `sandbox_network`: bubblewrap or `sandbox-exec` |
| Rules for single web addresses, masks for secrets, a proxy | No | The sandbox takes the network away whole; more needs a proxy of its own |
| An organization's managed settings | Partly | The runtime applies GitHub's, and cheaphand obeys when they forbid running without asking |

## Sessions

| | Here | How, or why not |
|---|---|---|
| Resume, continue, name, search | Yes | `/resume`, `-c`, `-r`, `/rename`; every folder in one table, this one first, by source, sorted, searched by name and by what was said. Sessions of Copilot CLI are in it and go on in a copy. The agent finds what was said in all of them |
| A fresh start | Yes | `/clear` or `/new`: the same folder, model and mode; the session before stays |
| Fork, rewind, undo, diff | Yes | The conversation, the files or both, and a rewind can be taken back |
| Delete, clean up | Yes | `cheaphand sessions remove ID`, `--older DAYS` |
| Export | Yes | `/export` to Markdown. A page, a gist or a link is for you to make from it |
| Worktrees | Yes | `-w BRANCH`, with `.worktreeinclude` |
| Several sessions, detached ones | Yes | Each window has its own, `/detach` leaves one at work, and any front end can join it |
| Cloud sessions, delegating to GitHub, steering from a phone, sync | No | Services of their own. `gh` does what a pull request needs |

## Context

| | Here | How, or why not |
|---|---|---|
| Compaction, by hand and by itself | Yes | `/compact WHAT TO KEEP`, `/compact with TEXT` for your own words, `/compact show` to look over the summary first, `/compact part` for a part; what was there stays word for word, one click or `/uncompact` away; `compact_at` by share or tokens, `compact_rules` by the model's size or name, `compact_keep` |
| What fills the context | Yes | `/context`, piece by piece, and the last line of the window |
| The model edits its own context | Yes | Neither of the two has it |
| Long output kept out | Yes | `output_limit`; the whole output stays in a file |
| Tool search | Yes | The model has one tool for all MCP servers, with a line for each, and looks up there what it needs; its own three to five are always there. `mcp_listed` gives it all of them whole |
| Automatic memory, server-side memory | No | Ask it to write into `AGENTS.md`, which you can read and change |

## Models

| | Here | How, or why not |
|---|---|---|
| Pick, default, effort | Yes | `/model`, `/effort`, `-m`, and the settings |
| Long context | Yes | `NAME:long`, for models that have it |
| A provider of your own | Yes | `provider`: what speaks like OpenAI, Azure or Anthropic, through the runtime |
| Models for planning, judging and sub-agents | Yes | `plan_model`, `judge_model`, `model` of a named agent, or name one when you ask for a sub-agent |
| Credits and quota | Yes | The session's in the bottom line and each turn's at its end, which `show_credits` turns off; `/usage`, by turn, model, sub-agent and side chat; `most_credits` limits what each message, goal or Run may use |
| Keeping the prompt cache during long tools | Yes | `keep_warm`, with the times by model in [cache.toml](../README.md#keeping-the-cache-warm) |
| Changing the model when one is overloaded, second opinions, fused models | No | The runtime tries again. `/model` is a word away |

## What you can add

| | Here | How, or why not |
|---|---|---|
| Skills | Yes | The usual folders of both, the shared `.agents/skills`, and the plugins that are on in either; the model gets one line for each. `/skills` adds and switches them |
| Slash commands of your own | Yes | Markdown files with `$ARGUMENTS` and `$1` |
| Sub-agents that start their own | Yes | Three levels, or up to 5 with `agent_depth`; they share the six places |
| Named agents | Yes | As sub-agents, or for the whole session with `--agent` or `/agents NAME` |
| Hooks | Yes | Run by the Copilot runtime, in its format and in Claude Code's |
| MCP servers | Yes | Local and over HTTP, sign-in, on and off, which holds in every session. They start on first use, or are shared between sessions, or start with each (`mcp_runs`); `cheaphand mcp import` copies yours from the other two |
| Plugins and marketplaces | Yes | `/plugins` and `cheaphand plugin`: add, `NAME@MARKETPLACE`, update, on, off, remove. [What of them isn't used](#plugins-of-the-other-two) |
| Instructions | Yes | `AGENTS.md`, `CLAUDE.md`, `copilot-instructions.md`, lines of `@FILE`, and rules for some files, of which the model gets the pattern and the path |
| The setup of another program | Yes | `/use-config copilot`, `claude` or `agy`: servers, plugins, hooks, rules and instructions, live, after a look at all of it. [What is used of each](#the-setup-of-the-other-three) |
| Your own system prompt and tools | Yes | In the settings, `/kinds`, or [profiles](profiles.md): a file with the prompt, the tools and the models they are for. A tool is a file with a schema and a command |
| Language servers, JavaScript extensions, output styles | No | A build says more than a language server and needs no setup. Style is a line in `AGENTS.md` or a profile |

## In the window

| | Here | How, or why not |
|---|---|---|
| Markdown, tables, code, diffs, folding, mouse, copying, search | Yes |  |
| Files with `@`, commands with `!`, history, editor, pictures | Yes | The model looks at pictures too, when a command names one in its output |
| Long pastes as one pill | Yes | `paste_pill` |
| Vim keys | Yes | `editor_mode: vim` |
| Light, dark, colorblind, no colors | Yes | `theme`, `background`, `colorblind`, `NO_COLOR` |
| Status line of your own | Yes | `status_command` |
| Notifications | Yes | In the terminal, in cmux, by a command of yours |
| Themes to edit, keys to rebind, banners, mascots, tips, voice | No | They make a program bigger and a task no better |
| Screen reader mode | No | Not yet; `cheaphand -p` prints plain text |

## Around it

| | Here | How, or why not |
|---|---|---|
| One task from a script | Yes | `-p`, `--output json` or `stream`, exit codes |
| Sessions on another machine | Yes | `cheaphand --host me@box`: the window here, the session there, over `ssh`; a cut wire loses nothing |
| Several machines at once | Yes | `/machine me@box`: their sessions in one list with those here |
| Moving a session to another machine | Yes | `/move box`: the conversation and the code as it stands, over `ssh`, with nothing pushed anywhere. Off until you turn it on |
| A server for other front ends | Yes | [docs/rpc.md](rpc.md) |
| Agent Client Protocol, SDKs in other languages, editor plugins | No | The server is a few JSON lines over a socket |
| Output that fits a JSON schema | No | Ask for JSON in the message and check it in the script |
| Sign-in | Yes | What is on the machine already, or `/login` |
| Doctor, completions | Yes | `cheaphand doctor`, `cheaphand completions` |
| Updating itself, telemetry, feedback forms, release notes in the program | No | It sends nothing about you anywhere |
| Web search and fetching | Partly | `curl` in `bash`, `"tools": ["web_fetch"]`, or an MCP server |
| Driving a browser or the desktop | No | An MCP server does it for those who need it |

## Plugins of the other two

178 plugins were added and read as they are on December 25, 2026: those that the marketplaces `awesome-copilot`, `claude-plugins-official` and `anthropics/skills` keep themselves. Every skill, agent, command and hook file in them was found. These are the differences:

- **Not used:** language servers, Copilot's extensions, output styles, themes, workflows, monitors, channels and MCP bundles (`.mcpb`). `/plugins` names what a plugin has of these. About one in three in `awesome-copilot` is an extension and nothing else.
- **Names:** what a plugin brings goes by its own name, and the first of a name wins. `/PLUGIN:NAME` works too.
- **Skills:** the model reads the file itself, so `$ARGUMENTS` in it isn't filled in; what you write after `/NAME` stands beside it. Of the front matter, `name`, `description`, `when_to_use`, `disable-model-invocation` and `user-invocable` count. Others, such as `allowed-tools`, `model` and `context: fork`, don't.
- **Commands:** `$ARGUMENTS` and `$1` to `$9` are filled in. A line such as `` !`git status` `` isn't run, and the model sees it as it is.
- **Agents:** `model` counts where it names one in full, and `tools` doesn't.
- **Hooks:** they run in the runtime, and Claude Code's names for tools (`Bash`, `Edit`, `Write`, `Read`, `Task`) mean the ones here. The arguments have the names they have here, so a file is `path` and not `file_path`. Those of a plugin that is used where Claude Code has it, see below, get both.
- **Options:** what a plugin asks its user for (`userConfig`) is read from the environment, as `CLAUDE_PLUGIN_OPTION_NAME`. A server that lacks one is left out, with a note.
- **Settings:** hooks and permissions in `.claude/settings.json` are used after `/use-config claude`, see below.
- **Sources:** folders, Git with a branch or commit, and GitHub. Not npm, zip archives or commands.

## The setup of the other three

`/use-config` uses what you have set up in Copilot CLI, Claude Code and Antigravity's CLI (`agy`). What each keeps where was taken from its documentation on December 26, 2026, and for the first two also from the files that Copilot CLI 1.0.129 and Claude Code 2.1.358 write. Antigravity was not at hand to be tried.

| | Copilot CLI | Claude Code | Antigravity |
|---|---|---|---|
| MCP servers | `~/.copilot/mcp-config.json`, but those turned off in its `settings.json` | `~/.claude.json`, for all projects and for this one | `~/.gemini/config/mcp_config.json`, and `.agents/mcp_config.json` of a trusted project |
| Plugins, with their servers and hooks | Those that are on | Those installed for you that are on, not those for one project | `~/.gemini/config/plugins`, without their hooks |
| Hooks | `~/.copilot/hooks`, `settings.json`, and `.github/copilot/settings.json` of a trusted project | `~/.claude/settings.json`, and `.claude/settings.json` and `settings.local.json` of a trusted project and of the folder in it where you are | No: they are told of a call in other words |
| Rules | What you let it run for good, by project (`permissions-config.json`) | `permissions` in the same files and in those of your organization. `deny` and `ask` of a project count untrusted, too. What a project lets run is taken from the folder where you are | `permissions` in `~/.gemini/antigravity-cli/settings.json` |
| Instructions | `copilot-instructions.md`, `instructions/` | `CLAUDE.md`, `rules/` | `GEMINI.md`, `AGENTS.md` and `rules/`, yours and the project's |
| For new sessions, where your settings here say nothing | Model, effort, context, model for plans, mode | Model by its full name, effort, plan mode | Plan mode |
| Skills and agents | Folders it names more, and none that is off there | As without it | `skills/` and `agents/`, yours and the project's |

What isn't used, and `/use-config NAME` names it with the reason:

- **Rules for single files and addresses** (`Read(./.env)`, `WebFetch(domain:…)`, `regex:…`), as there are none here. One that forbids or asks takes the rules with it that let run what it is about: with `Read(./.env)` forbidden there, `cat` isn't let run unasked here.
- **What can't be read or understood**: a file that isn't JSON, a list that is a text, a rule or hook in a form that nobody knows. If it may hold something back, no rule of that program lets anything run here until it is put right. The same goes for a plugin with a hook that looks at calls and that isn't used here, for example since `/plugins` has it off.
- **Modes that run things unasked** (`acceptEdits`, `allow-all`, `always-proceed`): pick yours with `/allow`.
- **Hooks that are prompts or agents**, that run in the background, or only for some calls (`if`), and those for the tools of MCP servers by name, which are called through one tool here. One that looks at all calls hears of a server's tool by another name, so then no rule lets those run unasked. What a hook that refuses writes for the model isn't passed on. One that is an address with a key in it is left out, as the runtime would need that in a file; what the others run is handed to it in its environment.
- **Servers whose key only the program itself can open**: Copilot CLI's keychain (`${secret:…}`), Claude Code's `headersHelper`, Google's own credentials.
- **Rules that say more there than their words**: Copilot CLI and Claude Code ask about a path outside the project whatever a rule says. So a rule that is taken over holds here only for what stays in the project, and not for `git -c`, `find -exec`, redirections, links that lead out, `.git`, `.claude` and the like, cheaphand itself, or what only the shell knows, such as `$X`.
- **Patterns of hooks and older answers** mean here what they mean there: `Bash|Edit`, `Bash,Edit`, `^(?!Read).*`, `{"decision": "block"}` and exit code 2 all hold a call back.
- **Hooks that are only known there**: those of `PermissionRequest`, and those in the front matter of a skill or agent. A hook that asks an address may say no in a way that isn't known here, so what it looks at isn't let run unasked.
- **Settings of Claude Code that hold something back**: `disableAllHooks`, the lists of allowed and denied MCP servers, what an organization leaves to plugins (`strictPluginOnlyCustomization`), and in a worktree what you forbade in the first checkout all count here. With its `sandbox` on and the setting `sandbox` off here, none of its rules lets a command run. A plugin that is on for you and off for a project, or the other way round, isn't used, and holds back what it looks at.
- **A tool that asks its user each time** (`requiresUserInteraction`) isn't known here as one, so a rule of yours that lets it run does.
- **What a hook lets run unasked** there runs unasked here as well, but never what you forbid or want to be asked about here, nor what something may forbid there that can't be said here.
- **Antigravity's list of plugins that are switched off**: it isn't documented where that is kept. What `plugins.json` excludes is left out.
- Status lines, output styles, sandbox settings, and `env`, which only fills in what servers name.

What it costs: a first request takes about 800 tokens here, with the prompt and all six tools, or about 740 with the five that a small model gets.
