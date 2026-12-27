# Slash commands

Typing `/` offers them, and `/help` lists them with the keys. Everything they do goes through the [local server](rpc.md), so another front end can do the same.

| | |
|---|---|
| `/help` | Keys and commands |
| `/model [NAME [EFFORT] [long]\|refresh]` | Pick or name a model for this session. In the list Left and Right set the effort and Tab the context. It shows what is known at once, and puts it right in place if Copilot has other models by now. `/model refresh` asks first and shows it then |
| `/effort [LEVEL]` | How hard the model thinks |
| `/mode [chat\|plan\|autopilot]` | How it works; Shift-Tab goes through them |
| `/plan [TASK]` | Look around and write a plan first |
| `/autopilot [TASK]` | Go on until the task is done |
| `/intent [pin [TEXT]\|unpin\|clear\|undo]` | Find out what to build in a chat beside this one, make a spec of it there and pin it to the session |
| `/intents [TITLE\|run\|pause\|N\|undo]` | The tree of sessions with their intents, which agents work through; with a title, a new one |
| `/inbox` | What waits for you, from every session |
| `/goal [GOAL\|intent\|resume\|off]` | Work until a check finds this met |
| `/permissions [ask\|edits\|auto\|all\|never]` | What runs without asking, and the exceptions to that |
| `/allow [all\|auto\|edits\|ask\|COMMAND]` | Let everything run, some of it, or commands that begin like this, such as `/allow npm test`. `/allow project COMMAND` keeps that for this project and `/allow everywhere COMMAND` for all; `/allow project edits` lets the project's files be changed. A tool goes by its name, one of a server as `SERVER/TOOL`, and one of your own as `/allow tool NAME`. `/allow off` asks again |
| `/ask COMMAND` | Always ask about commands that begin like this, written as for `/allow` |
| `/deny COMMAND` | Never run them |
| `/yolo [off]` | Run everything without asking; `off` asks again |
| `/settings [KEY VALUE]` | See and change the settings. A word, as in `/settings credit`, shows those that have it |
| `/new [MESSAGE]` | Start afresh in this folder, as `/clear` does; `/resume` has this session |
| `/sub [MESSAGE]` | Start a new session under this one, with an empty conversation |
| `/cd [FOLDER]` | Start a new session in another folder |
| `/resume [WORDS]` | Every earlier session, those of Copilot CLI too, of all folders with this one first. Type to search names, folders, IDs and what was said; `/resume ID` opens that one right away |
| `/go [WORDS\|-]` | Go to a review or a session: one list of both, with what waits for you marked. `/go -` goes back to the session before |
| `/machine [USER@BOX]` | Sessions on other computers, over ssh: see, add, sign in, remove |
| `/move [MACHINE\|stop]` | Move this session to another machine, with those under it, its whole conversation and its code. It says first what goes and what stays. Only there with the setting `move_sessions`. [How that works](../README.md#moving-a-session) |
| `/rewind` | Go back to an earlier message, with or without the files |
| `/retry` | Go on from where the model failed |
| `/undo` | Put back the files the last turn changed |
| `/fork` | Go on in a copy, from here or an earlier message |
| `/diff [turn]` | All changes in the folder, whoever made them: what isn't in the main branch yet, with what isn't committed and new files. On the main branch it is what isn't pushed. `/diff turn` shows only what the last turn changed, which is all there is outside a Git checkout |
| `/pr [LINK\|diff\|look\|update\|comment TEXT\|post]` | A session about a pull request: open one, get what is new, comment on it |
| `/pair` | See what the agent writes beside the conversation, as it writes it |
| `/app [copilot] [MESSAGE]` | Open this session in cheaphand's desktop app, or with a message a new one that begins with it. `/app copilot`, and in the desktop app `/app` alone too, opens the session, or the pull request that it is about, in the GitHub Copilot app; with a message, a new session there, in this repository and branch |
| `/review [WHAT]` | Look for bugs in the changes here |
| `/reviews` | The changes the agent sent you to review: title, description, commits and diff. `/send-review` asks it for one. Those in review-base have their address |
| `/init` | Write an AGENTS.md for this project |
| `/side [new] [QUESTION]` | A chat beside this one, which reads it and which it doesn't see. In there, `/model`, `/clear`, `/compact`, `/rewind`, `/fork` and `/delete` are about that chat alone, as in every chat beside a session, and `/resume` has the earlier ones |
| `/btw QUESTION` | Ask something there right away |
| `/compact [WHAT TO KEEP\|with TEXT\|show\|part]` | Put the conversation aside, with a summary or your own words in its place |
| `/session checkpoints [NUMBER]` | The checkpoints of this session, one for each time that it was compacted. A number shows that summary. `/session WORDS` is `/resume WORDS` |
| `/uncompact` | Put back what the last /compact put aside |
| `/context` | What fills the context |
| `/usage` | The AI credits and tokens used: by this turn, the session and each model |
| `/status` | The version, the session and how it is set up |
| `/doctor` | Check that everything it needs is there |
| `/copy [code\|output\|command\|id\|NUMBER]` | Copy the last answer, part of it, an earlier one, or the ID of this session |
| `/find WORDS` | Look for words in the conversation, the last first |
| `/links` | What you keep about this session: status, tags, links, pull requests |
| `/unread` | Mark this session as unread, until you come back to it |
| `/archive` | Put this session away, with those under it |
| `/archived [WORDS]` | The sessions you put away, to bring one back |
| `/delete` | Delete this session for good |
| `/rename NAME` | Name this session. Alone it gives you the name it has, to change |
| `/export [FILE]` | Write the conversation to a Markdown file |
| `/tasks` | What is at work: sub-agents, tool calls, commands in the background and what is scheduled. `x` stops one and leaves the rest, Enter opens it: a sub-agent as a conversation of its own, in which you can talk to it |
| `/every TIME MESSAGE` | Send a message again and again, such as /every 10m |
| `/after TIME MESSAGE` | Send a message once, later |
| `/schedules` | Messages that are sent later |
| `/queue` | What waits: messages, commands and another model |
| `/add-dir FOLDER` | Another folder that belongs to the work |
| `/skills [add SOURCE\|on NAME\|off NAME]` | The skills: run, add, switch, update, remove (/NAME runs one) |
| `/agents [NAME]` | List the named agents, or start a new session as one |
| `/profile [NAME]` | List the [profiles](profiles.md), or start a new session with one |
| `/kinds [NAME [KEY VALUE]\|add NAME of KIND]` | See and change the model, tools and prompt of [each kind of chat](profiles.md#other-kinds-of-chats): sessions, side and intent chats, `@ask`, and your own |
| `/plugins [add SOURCE\|remove NAME\|on NAME\|off NAME]` | The plugins: see, add, update, switch, remove |
| `/use-config [copilot\|claude\|agy [off]]` | Use what you have set up in Copilot CLI, Claude Code or Antigravity here too |
| `/mcp [on NAME\|off NAME]` | The MCP servers: sign in, and turn them on and off for good, one by one or all together |
| `/trust` | Load this project's instructions, skills and servers |
| `/login` | Sign in to GitHub Copilot |
| `/detach` | Leave while the model goes on |
| `/quit` | Leave, and end the session unless another window has it open |

Skills and the Markdown files of `commands` folders are slash commands too: `/NAME WHAT FOLLOWS`. Skills can be named further on in a message as well (`/tidy the shop and /ship it`): a `/` there offers them, and the model is told of each.

In the message box, `@NAME …` opens a chat of that kind beside the session: `@side`, `@intent`, or one of [your own](profiles.md#other-kinds-of-chats).

In a comment on a change, `@ask WHY` asks about the code. Another chat with a model and a prompt of its own answers in the thread, at once and without a Send, and the session's agent hears nothing of it. The first word of each comment decides: one without a name in front is for the agent that wrote the change, also under an answer, and then the agent gets the questions and answers above it as well. That holds in review-base too: on the pages of `rb web`, and in VS Code with its extension. `@! ask` is the same, and is refused where there is no such kind. What follows the name may be a command, which is about that comment's chat alone: `@ask /clear` begins anew, `@ask /compact` makes what was said a summary, `@ask /rewind` takes back the last question with its answer, `@ask /model NAME` has another model answer from then on, and `@ask /SKILL` runs a skill or a kept message of yours.

Some answer to the names they have elsewhere, which are offered once you type them. A command or skill of your own with such a name comes first: `/exit`, `/q` for `/quit`; `/clear`, `/reset` for `/new`; `/continue`, `/sessions`, `/history` for `/resume`; `/branch` for `/fork`; `/unarchive` for `/archived`; `/child` for `/sub`; `/config` for `/settings`; `/models` for `/model`; `/allow-all` for `/yolo`; `/cost`, `/stats`, `/credits`, `/tokens` for `/usage`; `/loop` for `/every`; `/search` for `/find`; `/bashes`, `/jobs` for `/tasks`; `/agent`, `/subagents` for `/agents`; `/profiles` for `/profile`; `/kind`, `/prompt`, `/output-style` for `/kinds`; `/signin` for `/login`; `/checkpoint` for `/rewind`; `/cwd` for `/cd`; `/machines`, `/remote` for `/machine`; `/share` for `/export`; `/plugin` for `/plugins`; `/use`, `/inherit` for `/use-config`; `/schedule` for `/schedules`; `/background`, `/bg` for `/detach`; `/diagnose` for `/doctor`; `/version`, `/env` for `/status`; `/pull`, `/pr-comments` for `/pr`; `/tree`, `/todo`, `/todos` for `/intents`; `/reasoning` for `/effort`; `/approvals`, `/allowed-tools`, `/reset-allowed-tools` for `/permissions`; `/compress` for `/compact`; `/memory`, `/instructions` for `/context`; `/name`, `/title` for `/rename`; `/keys`, `/shortcuts`, `/keybindings`, `/commands` for `/help`. And some of those are a setting here: `/theme` for `theme`, `/sandbox` for `sandbox`, `/autocompact` for `compact_at`, `/statusline` for `status_command`, `/footer` for `status_command`, `/notifications` for `notify`, `/vim` for `editor_mode`.

<a id="while-it-works"></a>
## While the model works

What you send while the model works, or while it writes a summary, stands over the message box until it is its turn. All of it is done in the order in which you typed it, and nothing overtakes a command.

| | |
|---|---|
| A message | Waits for the model's next step. Another one joins it, unless the model has it already or a command stands between them |
| A message with Ctrl-Q, Ctrl-Enter in the desktop app | Waits for the end of the turn, and another of these joins it |
| `/compact`, `/uncompact`, `/clear`, `/new`, `/rewind`, `/undo`, `/init`, `/review`, `/plan TASK`, `/autopilot TASK`, a skill or a message that you keep as a command, another model or effort | Waits until the turn is over, or the summary written, and what was said before it is done |
| `/goal GOAL`, `/goal intent` | Holds at once. A command that waits is done first |
| Everything else: what only shows something (`/usage`, `/context`, `/diff`, `/help`), what is allowed, the mode, `/btw`, `/side`, `/fork`, and going to another session | Is done at once, and the turn goes on |

- **Up** in the empty box brings the last of it back to edit: a message with all that joined it, a command, or the choice of another model. When the model got it at that moment, it says so.
- **Alt-M** sends what is typed and what waits right now, without waiting for the turn, which stops where it is. A command that runs is stopped with it. A sub-agent isn't: it goes on in the background, and the model hears of it once it is done. A summary is given up, and the conversation stays as it was. The line under what waits says which of these it is. In the window, `Send now` beside that line sends only what waits, and leaves alone what you are writing. In the terminal Ctrl-Enter does it too, where the terminal tells it from Enter, and so does Ctrl-X Ctrl-S. A question that waits for your yes counts as not answered, and what it was about isn't done.
- **Esc** stops the turn and sends nothing: what waits is held, and goes with your next message. Where something else ended the turn, such as a crash or `/quit`, what waits goes by itself once the session is open again.
- **Another model** shows as `old → new, queued` at the bottom until it is there, and a line in the conversation says when it is. Picking the one that is there drops the change, and a third one takes its place.

In the desktop app `/clear` waits for nothing: it opens a new session, and the one before works on.

## What was tried

A test types each command into a real session, with the real Copilot runtime and a scripted model, in six situations: a new session, after two turns, while the model works, while a command waits for a yes, after a fork and after a rewind. [What came of each](../crates/view/tests/commands.txt) is kept in the repository, and the test fails when any of it changes. `/login` is left out there because it asks GitHub for a code, and the ones that begin a turn or leave the session have a test of their own.

Not tried, because it takes an account: signing in with a real code, the list of models of a real account, and a turn of a real model.
