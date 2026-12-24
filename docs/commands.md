# Slash commands

Typing `/` offers them, and `/help` lists them with the keys. Everything they do goes through the [local server](rpc.md), so another front end can do the same.

| | |
|---|---|
| `/help` | Keys and commands |
| `/model [NAME [EFFORT]] [default]` | Pick or name a model |
| `/effort [LEVEL] [default]` | How hard the model thinks |
| `/settings [KEY VALUE]` | See and change the settings |
| `/new` | Start a new session |
| `/resume` | Go on with an earlier session |
| `/copy [code\|output\|command]` | Copy the last answer, or part of it |
| `/rewind` | Go back to an earlier message, with or without the files |
| `/undo` | Put back the files the last turn changed |
| `/find WORDS` | Look for words in the conversation, the last first |
| `/diff` | What the last turn changed in the files |
| `/fork` | Go on in a copy, from here or an earlier message |
| `/compact [WHAT TO KEEP]` | Summarize to free up context |
| `/rename NAME` | Name this session |
| `/export [FILE]` | Write the conversation to a Markdown file |
| `/skills` | List the skills (/NAME runs one) |
| `/plugins` | List the plugins |
| `/agents` | List the named sub-agents |
| `/mcp` | List the MCP servers |
| `/trust` | Load this project's skills and rules |
| `/yolo` | Stop asking before commands |
| `/usage` | Tokens of this session |
| `/login` | Sign in to GitHub Copilot with a code, or use the sign-in that `gh auth login` made meanwhile. Says who is signed in, and when a restart is needed |
| `/detach` | Leave while the model goes on |
| `/quit` | End the session and leave |

Skills and the Markdown files of `commands` folders are slash commands too: `/NAME WHAT FOLLOWS`.

## What was tried

Each command below was typed into the real terminal UI, in tmux, on the real Copilot runtime with a scripted model, and what the screen then said was compared with what it should. ✓ means that it did what it should there, which for some is to say why it can't be done now: a rewind, a fork and a summary wait until the model is done, and a model picked while it works is used from the next turn on. The commands in a column were typed one after the other in one session.

| |New|After two turns|While it works|While it asks|Resumed|Forked|Rewound|Not signed in|
|---|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| `/help` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/model` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/model NAME` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/model NAME default` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/model (unknown)` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/effort` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/effort LEVEL` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/effort (too much)` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/settings` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/settings KEY VALUE` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/settings (bad value)` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/settings (bad key)` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/rewind` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/undo` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/fork` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/find WORDS` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/diff` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/compact` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/rename NAME` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/rename (nothing)` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/export` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/resume` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/copy` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/copy code` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/copy (bad)` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/skills` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/plugins` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/agents` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/mcp` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/usage` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/trust` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/yolo` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/yolo again` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/login` |✓|✓|✓|✓|✓|✓|✓|✓|
| `/nope` |✓|✓|✓|✓|✓|✓|✓|✓|

`/new`, `/detach` and `/quit` leave the session, so they were tried apart, and so was `/model` with a list as GitHub Copilot sends it, in [`options_tests.blood`](../tui/options_tests.blood): names, sizes, prices, efforts, and models that are turned off.

Not tried, because it takes an account: signing in with a real code, the list of models of a real account, and a turn of a real model.
