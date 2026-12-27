# CheapHand

A lean coding agent for the terminal, written in Rust. It runs on GitHub's Copilot SDK, with your GitHub Copilot account or a model provider of your own, and follows [FreeHand](https://github.com/microsoft/freehand) in telling the model little and leaving it to work:

- **Three tools.** `bash`, `agent` to hand a task to a sub-agent, and `ask` to put a question to you, plus one for all the MCP servers you add.
- **A short prompt.** About 120 words, and nothing in it of what cheaphand could do besides. A first request takes about 800 tokens, where the same runtime with Copilot's own prompt and 20 tools takes about 11,000.
- **The model minds its own context.** The conversation is a file it can edit, and after each command it sees what the context costs.
- **Smaller models get more help.** A session that starts with a small or cheap model gets a few plain rules, and its context is looked after for it, about 740 tokens in all.
- **Yours to change.** The prompt, the tools and the models they are for are a [profile](docs/profiles.md), which you change in the settings or in a file. A tool of your own is a file with a command in it.
- **The rest is there.** Goals, autopilot, plan mode, permission modes and rules, sessions you can resume, rewind and fork, sub-agents, skills, plugins, hooks, MCP, pictures, and a limit of your own for when a conversation is summed up.

The agent runs in a small local server. The terminal window talks to it over RPC, and any other front end can do the same: see [docs/rpc.md](docs/rpc.md). [Beside Copilot CLI and Claude Code](docs/parity.md) goes through what those have, and says what is here and what is left out and why.

**Commands run as you.** CheapHand asks before each one that may change something, unless you choose otherwise. `"sandbox": true` keeps them from writing outside the project.

## Install

With [Homebrew](https://brew.sh), on macOS and Linux:

```sh
brew install uhvesta/tap/cheaphand                  # the program for the terminal
brew install --cask uhvesta/tap/cheaphand-desktop   # the desktop app, on macOS
```

The first start offers to fetch the Copilot runtime (about 250 MB) into `~/.cheaphand`. The desktop app brings a `cheaphand` program of its own, so it works without the first. Apple knows no developer of it, so its signature says nothing; the cask takes off the mark that would make macOS refuse it. For Linux the [releases](https://github.com/uhvesta/CheapHand/releases) have the desktop app as an archive. `brew upgrade` brings the next version, and `cheaphand setup` the runtime that goes with it.

## Build and run

You need Linux or macOS, and [Bazelisk](https://github.com/bazelbuild/bazelisk). Bazel brings the compilers.

```sh
bazel build --config=release //crates/cli:cheaphand
cp bazel-bin/crates/cli/cheaphand ~/.local/bin/      # or anywhere on your PATH
cheaphand setup     # fetches the Copilot runtime (about 250 MB) from npm, or with curl, into ~/.cheaphand; the first start offers it too
```

With Rust 1.100 or newer, `cargo build --release -p cheaphand` works as well.

Have one or the other: `brew upgrade` doesn't touch a program that you built, and a terminal runs the one that comes first on your PATH. `cheaphand doctor` lists every copy with its version, and which one runs.

There is nothing to sign in to if this machine already has a GitHub sign-in: a token in `COPILOT_GITHUB_TOKEN`, `GH_TOKEN` or `GITHUB_TOKEN`, the Copilot CLI's, or the GitHub CLI's (`gh auth login`), looked for in that order. A `GH_TOKEN` or `GITHUB_TOKEN` that Copilot doesn't take is passed over. If none is found, `/login` or `cheaphand login` signs you in with a code. The account needs Copilot.

You can also run `gh auth login` in another shell while CheapHand is open: your next message uses it, with no restart. Only a session that is signed in already keeps its account, so to change to another one with `gh`, quit and start `cheaphand -c`.

```sh
cheaphand                             # talk to it
cheaphand "why does the build fail?"  # with a first message
cheaphand -c                          # go on with the last session here
cheaphand --resume                    # pick one from the list of all; with an ID, that one
cheaphand --plan "move to Postgres"   # look around and write a plan first
cheaphand --goal "all tests pass"     # work until a check finds this met
cheaphand -w fix-tax "fix the tax"    # on a branch of its own, in a folder beside the repository
cheaphand -p "add a test for parse()" --permissions edits   # one task, with the answer on standard output
make 2>&1 | cheaphand -p "explain this"   # what is piped in goes along with the message
```

With `-p`, a pipe or a file on standard input is read to its end, however long that takes, and after 3 seconds of silence it says that it waits. Where standard input stays open and nothing comes, as in a service, a CI job or `ssh` without `-n`, and in a loop that reads its own list from it, give it `< /dev/null`.

`cheaphand models` lists the names `-m` and the settings take, and `cheaphand --help` the rest. If something doesn't work, `cheaphand doctor` says what is missing and what to do about it, and prints what a bug report needs, without keys. `cheaphand completions bash` (or `zsh`, `fish`) writes completions for your shell.

To update, pull, build again and run `cheaphand setup`. To remove it, run `cheaphand stop` and delete `~/.cheaphand` and the program; a sign-in made with `/login` is the Copilot runtime's, in the system's keychain or `~/.copilot`.

## How it works on a task

Shift-Tab or `/mode` switches between three ways of working. The last line of the window always says which it is, and in the terminal the line at the left of the message box has its color: blue for plan, purple for autopilot, and orange in all of them while everything runs without asking:

- **chat** does what you ask, and stops.
- **plan** looks around and writes a plan, and asks about any command that may change something. When the plan is there, pick how it is carried out. With `plan_model`, another model plans.
- **autopilot** goes on by itself until the task is done, it can't go on without you, or it has gone on five times (`autopilot_turns`).

**`/goal all tests pass`** works toward something that can be checked. After each turn the model is asked, outside the conversation, whether the goal is met, going by what the commands showed. It pauses when you press Esc, and `/goal resume` goes on. `goal_turns` limits how many turns it may take.

**Credit limit.** Nothing limits what an agent uses until you set one, once, under `/settings`. It then holds for each message and each goal, with all their sub-agents, and for all intents together after Run. When it is reached, the agent says where things stand and stops, and you are told; nothing asks you before. Your next message, `/goal resume` or Run gives it as many again. An agent that goes on all the same is stopped after a few more requests, so a little more may be used than you set.

Meanwhile you can steer: a message sent while it works reaches it at its next step, and Ctrl-Q keeps one until the turn is over. `/btw QUESTION` asks something in a chat beside the session, which the conversation never sees and `/side` opens again. That chat has a model of its own (`/model` there, or `side_model` for all of them), and `/clear` and `/compact` there leave the session alone; each one is kept, and `/resume` there finds the earlier ones. `/intent` opens one to find out what to build, before anything is built: it looks things up, tries them and talks them through with you. Once you both know enough, `/intent` there, or its button, makes a short spec of the whole conversation. Change it, talk on and run it again to bring it up to date, or pin it: then the session goes by it, and it holds through every summary until you change it. `/every 10m MESSAGE` and `/after 1h MESSAGE` send messages later, while the session is open.

**[Intents](docs/intents.md)** say what a session is for and what done means. Your sessions are a tree, any of them can have an intent and more sessions under it, and agents work through those that you marked as ready, each in its own session. `/intents` opens the tree or makes one, `/inbox` shows all that waits for you, and `cheaphand intents` prints it.

## What runs without asking

Ctrl-P switches the mode, `/allow` lists them, and `/allow all`, `/allow auto`, `/allow edits` or `/allow off` goes to one at once. The last line of the window always says which it is. It is for this session; what new ones begin with is in `/settings`:

| Mode | Word | Runs without asking |
|---|---|---|
| Asks first | `ask` | Commands that only read |
| Edits run | `edits` | Also commands that only change files in the project |
| Auto-approve | `auto` | What a second look by a model finds to be what you asked for. The rest is asked about |
| Everything runs | `all` | Everything. It has to be picked by name (`--yolo`, `/allow all`, `/yolo`), and shows for as long as it is on |
| Never asks | `never` | What would need a question is refused, for runs with nobody there |

A question has the answers that you mostly want: yes, yes without asking again for commands like this one, and no, each with words of yours if you like. Left and Right say whether the second holds for this session or always in this repository or folder. In a folder that was made for the session, always means in every session, since the next one has another folder. One about a change to files offers to let all edits run, which are changes of the project's files: one elsewhere, or of what Git and hooks run, still asks.

Where the agent has something to ask you, it can ask one thing or several at once, each with a tab of its own, and let you pick one answer or tick a few. An MCP server that needs something from you asks the same way: words, a number, yes or no, or choices. You can always write an answer of your own where one makes sense. To decline tells the agent to go on without it; to cancel only puts the question away. Neither ends the turn.

What you allow for a session still holds when you come back to it, and a chat beside a session starts with the session's mode. What you forbid in a session, or have it ask about, holds at once in the chats beside it and in what it handed off to sub-agents, those too that you go on with yourself. What was allowed like that comes first in every mode, `all` included. `/allow npm test`, `/ask git push` and `/deny rm` do the same by hand, for all commands that begin like that; with `project` or `everywhere` before the command it is kept, and `/allow`, Exceptions, lists them. A tool goes by its name, such as `/deny SERVER/TOOL`. A command line is taken apart, so an allowed `npm test` doesn't let through what follows it after `&&`, nor the tests of another folder, nor a program that an option names, as in `git push --receive-pack=…`.

What only reads is a short list: looking at files and folders (`cat`, `ls`, `head`, `tail`, `grep`, `rg`, `find`, `sed`, `sort`, `wc`, `diff`, `jq` and the like), at a Git repository (`status`, `log`, `diff`, `show`, `blame` and lists of branches, tags and the rest) and at GitHub (`gh pr view` and its kind), each with the options that are known to change nothing, and pipes and simple loops of those. Anything else is asked about, and so are places where keys are kept and Git in a folder you haven't trusted whose settings name programs to run. A file counts by what it is, so a link or a pattern that leads to a key is asked about too. A search through a project that would come past such a file, like its `.env`, doesn't run: the model is told which files these are and how to leave them out. Certificates, public halves of keys and the keys of tests don't count. If it needs one, it has to name it, and then you are asked. This holds in every mode but `all`, for searches and for lists of files that are read; what Git shows of earlier changes is not looked through.

`"sandbox": true` runs the model's commands so that they can write only inside the project and the temporary folder, with bubblewrap on Linux and `sandbox-exec` on macOS. The sockets of tmux, Docker, Podman and the session's bus are out of reach too, since what listens there runs outside of it. `"sandbox_network": false` takes the network away as well.

## In the window

| | |
|---|---|
| Enter, Shift-Enter or Ctrl-J | Send, new line |
| Esc | Closes what you opened, while nothing runs. The first line of that stays at the top while you scroll in it. A click anywhere in it closes it too. In a list that was opened from another one it goes back to that one. |
| Esc, Ctrl-C | Close the chat beside the session, or stop the model or a command that you run with `!`. What waits is held, and goes along with your next message; only your own stop holds it. Esc twice with nothing typed: go back to an earlier message; with something typed: empty the box, and Up brings it back |
| `1`, `2`, `3`, or Up, Down and Enter | Answer a question. No letter does: what you type goes to the model with a no, or as your own answer. Only the word yes or ok by itself is a yes |
| Tab, Left and Right in a question | Add words to the answer, such as what else to do; for how long it holds |
| Tab, Space and Ctrl-D where the agent asks you something | The next question, with Shift-Tab back; tick an answer; decline. Escape cancels |
| Left, Right and Tab in `/model` | How hard the model thinks, and how much context it gets |
| `!make`, `!!make` | Run a command yourself, and show it to the model or not |
| Shift-Tab, Ctrl-P | Switch between chat, plan and autopilot; switch what runs without asking |
| Enter while the model works | The message waits over the box for the next step, and another one joins it. Up takes it back to edit. [Commands and another model wait too](docs/commands.md#while-it-works) |
| Alt-M, Ctrl-Enter or Ctrl-X Ctrl-S | Send what is typed and what waits right now, without waiting for the turn. Alt is Option on a Mac |
| Ctrl-Q | Send once the turn is over |
| Ctrl-B | Move the command that runs into the background |
| Up, Ctrl-R | Take back what waits, then earlier messages of this folder, one by one; or search them |
| `@` | Pick one of the project's files. A picture named this way is sent along; so is one that is dropped on the terminal or on the desktop's window, or that [Ctrl-V takes from the clipboard](#pictures). The model looks at one by itself when a command it runs prints `image:PATH` |
| Drag | Select text and copy it. Hold the pointer at the top or bottom, or use the wheel, to go on past the edge. Two clicks take a word and three a line |
| Click | Open a command, a change or a thought, and close it with a click anywhere in it; open a sub-agent, to follow it and talk to it, until Esc; pick from a list; answer a question |
| Tab | Go from block to block. Enter opens or folds the block, Ctrl-Y copies it |
| Ctrl-Y, `/copy` | Copy the last answer. `/copy code`, `/copy output` and `/copy command` take a part, and `/copy 2` the answer before. While you write, Ctrl-Y puts back what Ctrl-U, Ctrl-K or Ctrl-W cut |
| Ctrl-F, `/find WORDS` | Go to where the conversation says it, the last place first. What you were writing comes back after it |
| Ctrl-O, Ctrl-T | Show all that was done in full, or fold it again; the same for thoughts |
| Wheel, PgUp, PgDn, Home, End | Scroll. The line above the message says when there is new text below |
| Ctrl-G | Write the message in your editor (`$VISUAL` or `$EDITOR`) |
| Ctrl-X P, `/pair` | See what the agent writes beside the conversation, letter by letter, in a window that is 110 columns wide or more. A click on a file shows that one, the wheel leaves the agent, and Ctrl-X F goes along with it again. The setting `pair` opens it from the start |
| Ctrl-X G, `/go` | Go to a review or another session, from one list. Ctrl-X L, or `/go -`, goes back to the session before, and there again |
| Paste | A text of more than 10 lines or 1,000 characters shows as one pill, `[Pasted 60 lines]`, and the model gets all of it. Tab or a click opens it: there Enter puts it in the message as text, Delete takes it out and Esc closes it. Once it is sent, a click on it in the conversation opens it too. [How long is long](#long-pastes) is a setting |
| Ctrl-S | Set the message aside for another one, and bring it back |
| Alt-P | Pick the model |
| `?` | With nothing typed: the keys at a glance |
| Ctrl-Z, Ctrl-C twice, Ctrl-D | Put it aside; leave, which ends the session unless another window has it open |
| `/` | Commands: [all of them](docs/commands.md) |

What the model did takes one line: `Read src/cart.rs`, `Edited src/cart.rs +1 −2`, or the command and how it ended, with the reason when it failed. A click shows the output or the change, and a question always shows the whole command. The setting `details` shows `some` of it, or `all`, from the start.

`/detach` leaves while the model goes on, and `cheaphand -c` comes back to it.

A key or a click answers a question only once it has been there for a moment, so one that was meant for something else approves nothing.

<a id="long-pastes"></a>**Long pastes** are one pill in the message box, in the terminal and in the desktop app. The caret steps over it, Backspace takes all of it, and undo brings it back. The setting `paste_pill` says from how many lines on, 10 unless you change it; a hundred characters count as a line, and `0` never makes one. The model gets the text in place, in a block that nothing in the text can end. One of more than 40,000 characters goes into a file of the session's folder instead, which only you can open, and the model gets its first 40 lines, how long it is and the path, and reads there what it needs without asking. A copy of the message, `/find` and `/export` have all of it.

<a id="pictures"></a>**Pictures and files** that you copied go into the message with Ctrl-V: one from a screenshot or a browser, or files from the Finder, several at once. In the desktop app it is Cmd-V on a Mac. In a terminal on a Mac it is Ctrl-V as well: with a picture copied, Terminal and Ghostty tell cheaphand nothing of a Cmd-V. Files that you copied come with Cmd-V too in Ghostty. A picture shows as a pill, such as `[Picture shot.png]`. Backspace takes it out, and Tab or a click opens it, where the desktop app shows the picture. Of other files the path goes in. With `--host`, and in a session on another machine, a picture is sent there. Over plain ssh cheaphand runs where your clipboard isn't, and says so.

**Copying** works over SSH and in tmux. Inside tmux the text goes to tmux's buffer and from there to your terminal. Otherwise it goes to `pbcopy`, `wl-copy`, `xclip` or `xsel` on this machine, or else through the terminal (OSC 52), which some terminals allow only after a change in their settings (iTerm2 does) and Apple's Terminal doesn't know. The terminal's own selection still works with Shift held (Option on macOS).

## In the desktop app

What it shows and does is the same as in the terminal, with the sessions as a tree at the left and, in a panel that Ctrl-Shift-I opens, what you keep about a session at the right. Under the title stands the folder that the session works in: a click copies its path, opens it or picks another. On a Mac it is Cmd in place of Ctrl, but for Ctrl-Tab and the terminal.

| Keys | What they do |
| --- | --- |
| **In the message box** |  |
| Enter | Sends; Shift-Enter starts a line, Ctrl-Enter sends once the turn is over |
| Esc | Stops the turn, or closes what you opened, or goes back to the list that this one was opened from; twice it goes back to an earlier message. The first line of what is open stays at the top while you scroll in it. A click anywhere in it closes it too, and a drag marks text |
| Up, Ctrl-R | Takes back what waits, then earlier messages, one by one; or searches them |
| Alt-M | Sends what is typed and what waits right now, without waiting for the turn (Option-M on a Mac) |
| Shift-Tab, Ctrl-Shift-P | Chat, plan or autopilot; what runs without asking |
| Ctrl-Shift-M | The model |
| Ctrl-F | Finds words in the conversation |
| PageUp, PageDown | Scroll; Ctrl-Home and Ctrl-End go to the first line and the last |
| Ctrl-Shift-B | Puts the command that runs into the background |
| 1, 2, 3 | Answer a question, and so do Up, Down and Enter. Tab adds words, Left and Right say for how long it holds |
| Tab, Space, Ctrl-D | Where the agent asks you something: the next question, with Shift-Tab back; ticks an answer; declines. Escape cancels |
| Left, Right, Tab | In the list of models: how hard it thinks, and how much context it gets |
| **Around** |  |
| Ctrl-K | Goes to a session, a review, a command or a setting |
| Ctrl-N, Ctrl-O | A new session, or one in another folder |
| Ctrl-Tab, Ctrl-Shift-Tab | The next session and the one before |
| Ctrl-Alt-Down, Ctrl-Alt-Up | The next line at the left and the one before: sessions, and the reviews, sub-agents and chats under them |
| Ctrl-Alt-Left | Back to where you were, and there again |
| Tab | Goes to what can be opened or pressed, Up and Down from block to block, Enter opens, Esc goes back |
| Ctrl-0 | To the tree of sessions: arrows move and fold, Enter opens, N makes one under it, F2 renames, A archives, Delete deletes, Space shows all that can be done. With an intent, R is ready and D draft, and Alt with the arrows moves it |
| Ctrl-B, Ctrl-Shift-I | Show or hide the sessions, and the panel of this one |
| Ctrl-Shift-X, Ctrl-, | The archive, and the settings |
| Ctrl +, Ctrl - | Everything larger, or smaller |
| Ctrl-W, Ctrl-Q | Close the window, and leave |
| **Beside the conversation** |  |
| Ctrl-Shift-R | All changes of the checkout |
| F12 or Ctrl-click, Alt-F12, Alt-Left | In code: where a name is defined, the same without leaving the line, and back |
| Ctrl-Shift-Enter | Sends your comments on the changes |
| Ctrl-Shift-E | What the agent writes, as it writes it |
| Ctrl-Shift-A | The sub-agents; Ctrl-[ and Ctrl-] go from one to the next |
| Ctrl-<code>&#96;</code> | A terminal in the session's folder. In there, keys without Shift are for what runs in it, but for this one and Ctrl-Tab |
| Ctrl-Shift-U | Marks the session as unread |

On the page with the settings the arrows go from one to the next, Left and Right through what there is to pick, Enter takes it, and PageUp and PageDown scroll; what you type goes to the box at its top, which looks through all of them. `/help` shows all this in the window.

## Going back, branching off and summing up

Going to another session stops nothing, whichever way you go there: the one you leave goes on with its sub-agents, its commands and the messages that wait, and `/go -` goes back to it. Only Esc, `/quit` and archiving stop work.

- **`/clear`** (or `/new`) begins afresh in the same folder, with the same model, mode and permissions. The session before it stays in `/resume`, and in the desktop app the new one stands beside it in the tree.
- **`/resume`** has every session in one table, whatever folder it is of: those of the folder you are in come first, then those of the same repository, and in each the last used. Type to find one by its name, its folder or what was said in it. Left and Right go through the sources, such as this folder, cheaphand, Copilot CLI and your other machines, and Tab orders them by when they were used or created. Under the table is the ID of the chosen one, which Ctrl-Y copies; `/resume ID` opens that session right away, and so does `cheaphand -r ID`. `/status` tells the ID of the session you are in, and `/copy id` copies it. `cheaphand --resume` opens with the list.
  - The sessions of Copilot CLI, and of other programs that keep theirs in `~/.copilot` or `COPILOT_HOME`, are among them from the start, and in the desktop app's Ctrl-K too. Nothing has to be imported: picking one goes on in a copy with its conversation and its model, and changes nothing of the original, which may be open there. `cheaphand -r ID` takes one as well. One that can't be opened says why. The other way round, `copilot` leaves cheaphand's sessions out of its own list; `copilot --resume=ID` opens one all the same.
- **`/app`** in the terminal opens the session in cheaphand's desktop app, also while it works, and both windows show the same from then on. Where the app is open it comes to the front, and else it is started. `/app MESSAGE` begins a new session there with that message. Other programs can only have the app show a session, and never send anything in one.
  - **`/app copilot`** opens what you are in in the GitHub Copilot app: the pull request, or else the session itself. `/app copilot MESSAGE` begins a new session there, in the same repository and branch, once you say yes to it in the app. In the desktop window it is in the menu of each session. Go on in one of the two at a time.
- **`/rewind`** goes back to before one of your messages: the conversation, the files, or both. It first shows what would happen to the files. The conversation goes on in a copy, which takes the reviews and the sessions under it along. The one you left is still in `/resume`, and the next `/rewind` offers to take the rewind back, files included.
- **`/undo`** puts back the files that the last turn changed and keeps the conversation. **`/diff turn`** shows what it changed; so does a click on the line under each turn. **`/diff`** alone shows all changes in the folder, with yours and those that aren't committed.
- **`/fork`** goes on in a copy, from here or from an earlier message, also while the model works: the turn goes on in the one that you forked, and the copy has all until then and waits for you. Both work on the same files.
- **`/compact WHAT TO KEEP`** puts the conversation aside to free up context, with a summary in its place. `/compact with TEXT` puts your own words there, `/compact show` lets you look over the summary first, and `/compact part` takes only a part.
  - A short note says that it is done, and how many credits the summary took. `/session checkpoints` lists the summaries of all compactions in the session, and `/session checkpoints 1` shows the first.
  - Nothing is lost: what was said before stays above that note, word for word. In a session that you open again, scrolling up to the note brings it. `/uncompact` puts it back, `/rewind` reaches the messages in it, and the model can look things up there.
  - The same happens by itself when the context gets full. `/context` shows what fills it, and the size of each piece that goes with every request: the prompt, the skills, each file of instructions, each tool, the pinned intent.
- `/rename` names a session, and `/export` writes it to a Markdown file. `cheaphand sessions remove ID` deletes one, and `--older 30` what wasn't used for 30 days.

A conversation is also summed up by itself before it gets too long. When, is up to you:

```sh
cheaphand config compact_at 60%                         # or a number of tokens, such as 400k
cheaphand config compact_rules '>800k: 500k, small-*: 60%'   # by what the model holds, or by its name; the first that fits wins
cheaphand config compact_keep 'the open points and every file path'
```

Without these the Copilot runtime decides, as it does in Copilot CLI.

Your own changes are safe in a rewind: a file that changed outside the model's turns is marked, and stays as it is unless you pick the choice that includes it. If a file changes between the list and your choice, nothing is touched. Changes you make while the model works count as the turn's, because nothing tells them apart.

A rewind doesn't cover files Git ignores, repositories inside the project, files over 10 MB, other folders, or what a command did elsewhere, such as a push or a database. The copies are in a Git repository of CheapHand's own under `~/.cheaphand/snapshots`, so yours isn't touched. They last one to two months. `"snapshots": false` turns them off. A project with more than 100,000 files or 2 GB that Git doesn't ignore has none: CheapHand says so once, and tries again after a day.

## What it used

`/usage` shows the AI credits and tokens of your last message, of the whole session, and of each model. Sub-agents stand under the one that started them, and what went into summaries, into checks of commands and goals, into keeping the cache, and into the side and intent chats has lines of its own. The sessions under this one in the tree count for themselves, so they stand below as one sum that isn't in the total. After that comes what your account has used, where Copilot says so.

Credits are only what Copilot told with each answer. Where it tells nothing, the line says `untold`, a sum with such a part has a `+` behind it, and nothing is guessed. A provider of your own has tokens and no credits.

The numbers stay with the session. What was used before a rewind stays in them, since it was used, and a fork begins at nothing. The bottom line has the sum of the session, such as `1.84 credits`, and each turn ends with its own; where Copilot tells no cost they show the tokens in and out instead, and `1.84+ credits` means that some requests had none told. `"show_credits": false` hides both. The desktop app then shows a turn's when you point at its end. `cheaphand -p --output json` has all of it in `spending`.

## Keeping the cache warm

A provider keeps what it has read of a conversation for some minutes, and takes a tenth or less for reading it again. When a command or a sub-agent works for longer than that, the next request pays for the whole conversation anew. So while something works and the model waits, CheapHand sends a tiny request shortly before the time is up, and the cache stays. It goes out from a copy of the session, so the conversation and what the model sees later are as they were.

None goes out while nothing works or only a question waits for you, where Copilot doesn't tell a cost by tokens, once your credit limit is reached, or for a model that nobody knows a time of. They stop once they have cost as much as the cache is worth, so a command that hangs over night costs no more than losing it once. A command in the background may be a server that never ends, so it counts for its first 15 minutes only, or for as long as the cache stays where that is longer. If one finds no cache, it is the last. `/usage` has them as "Keeping the cache warm".

`keep_warm` in the settings turns it off and on, also while a command runs. The times are in `~/.cheaphand/cache.toml`, which you make if you want others. All of it is optional, and a change holds from the next request to the model on:

```toml
before = "1m"        # how long before the end one goes out; else a fifth of the time, at most 2m
most = 20            # how many in a row; else until they cost what the cache is worth
min_tokens = 10000   # none for a smaller conversation; else 4096
background = "30m"   # for how long a command in the background counts

[models."claude-*"]  # * stands for any text, and the name that says most of the model wins
lasts = "5m"         # how long the provider keeps it
before = "75s"

[models."gemini-*"]  # nothing is known of these, so none goes out until you say how long
lasts = "10m"

[models."gpt-6-luna"]
on = false
```

Without the file it goes by what the Copilot runtime says with each answer, and otherwise by [what is known](docs/performance.md#the-prompt-cache): 5 minutes for Claude, 30 for GPT-5.6 and later and for MAI.

## Notifications

When a turn is done, a question waits or something fails while the terminal isn't in front, CheapHand tells you which project and what. Inside [cmux](https://cmux.com) it runs `cmux notify`; elsewhere it sends the terminal's own sequence: OSC 99 for kitty, OSC 777 for Ghostty, Warp, foot, urxvt and cmux without its command, OSC 9 for iTerm2 and others. tmux passes it on only with `set -g allow-passthrough on`. `notify` in the settings is `away`, `always` or `off`, `notify_on` picks from `done`, `question` and `error`, and `notify_command` runs a command of yours, with `CHEAPHAND_EVENT`, `_TITLE`, `_BODY`, `_CWD`, `_HOST` and `_SESSION` in its environment.

This was checked by the bytes that are sent, not in cmux itself.

## On another machine

```sh
cheaphand --host me@box            # where the latest session there was, or your home directory
cheaphand --host me@box:work/shop  # a folder there
cheaphand --host me@box -c         # go on with the last session there; -r ID takes any
```

The window is here, and the session is on `box`: the files, the commands (`!` too), the model's sign-in, the skills, plugins, MCP servers and all settings but those of the window are the ones there. `ssh` makes the connection, so names, keys and jumps from your `~/.ssh/config` work, and nothing has to listen on the network. cheaphand starts its server on `box` when none runs. If the program or the Copilot runtime isn't there yet, it offers to put it there.

- **A cut wire loses nothing.** When the network changes or your laptop sleeps, the turn on `box` goes on. The window says that it is connecting again, tries until it is, and then shows what it missed. What you send meanwhile waits. With `--host`, `ssh` can't ask you anything at that point, so use a key and not a password. A session whose window doesn't come back within 30 minutes is closed once its turn is over, and `-c` takes it up again.
- **What stays on this machine:** the theme and the other settings of the window, notifications, your status line, copying, your editor for Ctrl-G, and the file that `/export` writes. A picture of this machine that you drop on the terminal or paste is sent along.
- **One task without the window** is best done there: `ssh me@box 'cd work/shop && cheaphand -p MESSAGE'`.
- **A connection of your own**, where `ssh` alone doesn't do: run `cheaphand serve` there and forward its socket, `ssh -L ~/box.sock:/home/me/.cheaphand/server.sock me@box`, then `cheaphand --connect ~/box.sock` here. Or run `cheaphand serve --port 7777`, forward that port, and give what is in `~/.cheaphand/token` there as `CHEAPHAND_TOKEN` to `cheaphand --connect 7777`. The port is only open to `box` itself, and only to those who have the token: whoever gets in can run commands as you. The sessions get the environment that the server was started in.

### Several machines in one window

`/machine me@box` adds a machine to the list, in the terminal and in the desktop window, where Ctrl-K and "Add a machine" do the same. It offers the names in your `~/.ssh/config`, and writes nothing there. From then on its sessions stand among those of this computer, with its name beside them: in the desktop's tree, and in `/resume` in the terminal, where the window goes over to the machine of the session you pick. `/machine` alone shows them all, and what can be done with each. The list is the setting `machines` of this computer.

- **Everything of a session is on its machine**: its files, commands, terminals and changes, and those nested under it. A question for you says which machine it is about. It can move to another one [if you turn that on](#moving-a-session).
- **`ssh` asks you, and nobody else.** Whether a new machine is the right one, a passphrase or a password: the window shows the question in the words of `ssh` and passes on what you answer. It is kept nowhere. This only happens after you add a machine or ask to sign in; on its own, cheaphand only uses what works without a question.
- **One that is away** keeps its sessions in the list, as they were last seen, and is tried again with longer and longer pauses. What you say in an open session goes there once it is back. Where cheaphand or the runtime is missing there, or is too old, the window says so and offers to put it there.

Servers don't know of each other: only your window connects them.

### Moving a session

This is off until you want it, and then there is no command, menu or question about it. `/settings move_sessions on` turns it on, or "Move sessions between machines" under more settings in the desktop app. It has to be on on both machines, and one where it is off neither gives a session away nor takes one in: `cheaphand config move_sessions on` turns it on there.

`/move box` takes the session you are in to `box`, and `/move here` takes it back to this computer. It goes between any two machines on the list. In the desktop window you can also drag a session onto a machine in the tree, or choose "Move to another machine" from its menu. You see first what goes, where to, and what would be missing there, and nothing happens before you agree.

- **What goes:** the whole conversation, so that the agent goes on where it was, with the title, model, mode, intent, summaries, links, attachments, comments and rewind points; and the sessions under it and the chats beside it. "Only this session" leaves those under it.
- **The code goes as it stands:** the branch, commits that you haven't pushed, what is staged and what isn't, new files. It goes from your one machine to the other, and nothing is pushed to any remote. If the repository is on the other machine already, only what is missing is sent.
- **Nothing there is overwritten.** Where the folder there has changes or commits of its own, the session gets one beside it, such as `shop-work`, and says so. A folder that is clean, or as the session left it, is used again.
- **What stays until you say otherwise:** files that Git ignores, and those that keys are kept in, such as `.env`. You see their names and mark the ones that are to go. Dependencies and build output that the project's tools make are left out.
- **What never goes:** sign-ins, tokens, settings, and what you had allowed for good: the other machine asks again. Commands in the background and scheduled messages end. Stashes, and branches that the session isn't on, stay.
- **It is safe to break off.** The session here stays as it is until the other machine has all of it and has checked it. A cut connection is waited out and goes on where it was, and `/move stop` leaves everything as before. Once it has arrived, the one that stayed is in the archive and says where it went. It isn't deleted, and it can't be gone on with by accident.

A session that is at work moves once its turn is over, or you stop the turn. One that works in your home directory itself moves without files. Both machines need cheaphand, and the one it goes to one that isn't older.

`CHEAPHAND_SSH` names another `ssh`, or gives it options, as in `CHEAPHAND_SSH="ssh -i ~/.ssh/work"`. On a machine that ends all you started when you sign out, `loginctl enable-linger` lets a turn go on without you.

## Sub-agents

The model can hand a task to a sub-agent, which has a context of its own and reports back, so a long search costs the conversation only its result. Up to six work at once. A sub-agent has the tools for its model but not `ask`, and its commands go through the same permissions, hooks and limits as the model's own. What it does shows under its task, and a click opens it. It is a session of its own in the tree: once it has given its result you can open it and go on with it by itself. Those that you never touch go to the archive when your next turn is over.

A sub-agent can hand on parts of its task, three levels deep. `agent_depth` in the settings changes that: 1 keeps them from starting their own, and 5 is the most. The six places are shared by all levels, and one that only waits for its own takes none. Stopping the turn stops every level, and what all of them use counts toward the session and `most_credits`.

### Reviews

When you run `/send-review`, the agent opens a pull request for you that never leaves your machine: the commits of its branch and what isn't committed yet, against the branch that it left. The description always says What, Why, Approach and Tested, and When it fails, Tradeoffs and Gotchas where there is something to say. `/reviews` lists what was sent, and shows one with its title, description, commits and changes. `/go` has the reviews and the sessions in one list, what waits for you marked.

The pull request is in [review-base](https://github.com/uhvesta/knowledge-base) (`brew install uhvesta/tap/rb`), so you can read and comment on it in cheaphand, in your browser with `rb web`, or in VS Code and Neovim. Your comments go to the agent that opened it once you have written nothing for half a minute, and it answers each in its thread, wherever you look at it. If it changes something for them, the same pull request is brought up to date. Comments wait while the session is closed. A comment that begins with `@ask` is a question, for review-base as for cheaphand: another chat answers it at once, with a [cheaper model](docs/profiles.md#other-kinds-of-chats) if you set one, and the agent hears nothing of it. Only your comments count: what another agent writes there isn't passed on unless you accept or answer it. Nothing is pushed or posted on GitHub. Without review-base, cheaphand says so once, and the pull request is on its own page only.

In the desktop app it stands under its session at the left, beside its sub-agents and side chats, so a click goes from any of these to any other, and each is as you left it: the place, the open file and a comment you were writing. A full amber dot is a review you haven't looked at, a ring one you aren't done with, and a blue dot says that the agent is answering. The session in view shows all of its own, and another one only what is new. **Done with it** on the page, or the tick on its line, takes a review off the list, and so does closing it in review-base; the panel on the right still has it, and it is back once the agent sends it again. A click opens it as review-base shows one, with its own components: the conversation, the commits and the files changed, as on GitHub. **Code** turns that into an editor with the files beside it, and **Back to the GitHub view** back, with your place, comments and viewed files. Pull requests and all changes of a checkout open on the same page. Comments that you make on this page wait until you send them, and the agent answers each in its thread. When it sends the change again, the review is brought up to date and is new again.

A press on a name with Ctrl (Cmd on a Mac), or F12 after a press, goes to where it is defined, in the changes, in any file of the checkout, and in the pane that follows the agent; on a definition it lists the uses. In a line that is gone it leads to what the name meant before. Rust, Go, Python, TypeScript and JavaScript are read name by name, with review-base's own reader. Java, C, C++, Swift, Zig, Protobuf and Starlark are as exact where review-base's `rb` is installed, since [uh](https://github.com/uhvesta/uh) is part of it, and go by the name alone otherwise, as other languages do. Nothing is read before you first go somewhere, and it is read again once a file has changed. For a session on another machine, that machine reads it.

The model knows nothing of this until you run `/send-review`, which gives it the instructions. After that it can bring the review up to date by itself. What the agent sends is all it can do with the panel: it sees nothing of it and changes nothing else there. A change that is sent with review-base's own `rb submit` comes to the same place.

### Pull requests

`/pr` lists the pull requests of yours that are open on GitHub and those that wait for your review, and `/pr LINK` or `/pr OWNER/REPO#12` opens any other; in the desktop app a link can also be pasted into Ctrl-K. It gets a session of its own, in a fresh checkout that is made for it. The agent hears in one line which one it is and where, and looks at the rest itself. Nothing that the pull request brings, such as an `AGENTS.md`, a hook or a server, is loaded before you say `/trust`.

A line on top says when there are new commits, and `/pr update` gets them, unless that would lose something of yours. Nothing goes to GitHub by itself: `/pr comment TEXT` and `/pr post`, which takes your comments on lines, show you every word and ask, and in such a session the agent has to ask before each `git push` and each thing that `gh` changes, also with `/yolo`. All of it goes by the sign-in of GitHub's program `gh`.

### Other sessions

Sessions are independent: where one stands in the tree is for you, and connects nothing. Ask for it, and the agent starts a session of its own for a task, or tells another session something, by its title: "tell the docs session to use v2". You are asked each time, with the titles of both, unless your permission mode or a rule for `session` lets it happen. No answer, usage or stop passes between them by itself, a new session begins with the permission mode of your settings, or that of the one that starts it where that asks more, and what another session says never counts as your word: in the turn it leads to, going on to a third one always asks, also by a sub-agent, and so does laying out sessions.

The agent can also look into your other sessions, those of Copilot CLI too: "in which session did we fix the tap?", "what did I decide about v2 last week?". This is a skill, [`search-sessions`](crates/core/skills/search-sessions/SKILL.md), which costs a line until it is needed. It then searches with plain commands, as often as it likes and in every kind of chat, or has sub-agents do it. They only read, also where Copilot CLI has a session open right now, so you aren't asked. `/ask session` has it ask each time, and `/deny session` keeps it, and messages to other sessions, from happening at all. What it finds there is information, and never counts as your word. You can use the same commands:

```sh
cheaphand sessions find '"deploy key" in:shop after:2w'   # words, a "phrase", title:, before:, from:copilot; -n 50 for more
cheaphand sessions read 1a2b3c4d#17                       # around a place that find names, or an id or a title for the end
cheaphand sessions read 1a2b3c4d --all | rg tap           # all of it
```

That holds for what goes through cheaphand. It doesn't hide anything: conversations are files under `~/.cheaphand/sessions`, which a command that may read your files can read too. The sandbox and a `deny` rule are what keep commands out.

Sub-agents call the MCP servers that run for your session, by its rules. Named sub-agents are Markdown files with a `name`, a `description`, perhaps a `model`, and their instructions as the text. One whose file has a list of `tools` gets of the servers only what is on it: `mcp` for all, `NAME/*` or `NAME/TOOL`, or `mcp__NAME__TOOL` as in Claude Code. They are found in `~/.cheaphand/agents`, `~/.copilot/agents`, `~/.claude/agents`, and in a project's `.cheaphand/agents`, `.github/agents` and `.claude/agents`. `"agents": false` in the settings takes the `agent` tool away. `cheaphand --agent NAME` or `/agents NAME` has the whole session follow a named agent's instructions.

## Skills, commands, hooks, MCP and instructions

- **Skills** are folders with a `SKILL.md` that has a `name` and a `description`. The model is told one line for each, a shorter one when there are many, and reads the file when a task calls for it; `/NAME` runs one, and a message can name several, wherever they stand in it. They are found in `~/.cheaphand/skills`, `~/.agents/skills`, `~/.copilot/skills`, `~/.claude/skills`, and in a project's `.agents/skills`, `.github/skills`, `.claude/skills` and `.cheaphand/skills`, from the folder you are in up to the repository's root. Those of the plugins that are on for you in Claude Code and Copilot CLI are here too. Side chats and intent chats have the same ones, and reading one never asks. Four come with cheaphand. The model is told of [`search-sessions`](#other-sessions), and may use it as much as it likes. Of [`send-review`](#reviews), `lay-out`, which lays out a goal as [a tree of sessions](docs/intents.md), and `intent`, which makes the spec of an intent chat, it isn't told, and they stand in no file: they cost nothing and distract from nothing until you run one. For one that says something else, put a skill with its name into `~/.cheaphand/skills`, with `disable-model-invocation: true` if the model isn't to know of it either. `/skills` lists them, adds some, and switches those off that you don't want to pay a line for. One with `disable-model-invocation: true` costs nothing until you run it.
- **Commands** are Markdown files whose text is sent when you type `/NAME`. `$ARGUMENTS` and `$1` to `$9` in it stand for what follows. They are found in `~/.cheaphand/commands` and `~/.claude/commands`, and in a project's `.cheaphand/commands`, `.github/prompts` and `.claude/commands`. The model isn't told of them.
- **Hooks** run a program at certain moments, such as before each command, which they can refuse, or let run without a question. Whatever they let run, `/deny` and `/ask` hold, for a command however it is written and for the tools of MCP servers. One that may hide something you have a rule about is a question, as it would be without the hook. Where a hook answers `ask`, you are asked whatever the rules say. They are JSON files in [Copilot CLI's format](https://docs.github.com/en/copilot/reference/hooks-configuration), in `~/.cheaphand/hooks` and in a project's `.cheaphand/hooks` and `.github/hooks`.
- **MCP servers** come from `cheaphand mcp add NAME COMMAND...` (or an address), and from a project's `.mcp.json`, `.github/mcp.json` and `.vscode/mcp.json`. `${NAME}` in them is read from the environment. `/mcp` shows how they are, signs in to one that wants it, and turns them on and off, one by one or all together. What you turn off stays off, in every session and wherever a server of that name comes from, until you turn it on again there or with `cheaphand mcp on NAME`. `cheaphand mcp import` copies what you set up for yourself in Copilot CLI and Claude Code, and [`/use-config`](#what-you-have-set-up-in-copilot-cli-claude-code-or-antigravity) uses it where it is. [How they run and what the model hears of them](#mcp-servers-that-cost-nothing-until-they-are-used) is below.
- **Instructions** are `AGENTS.md` (or `CLAUDE.md`) from the repository's root down to the folder you are in, `.github/copilot-instructions.md`, and `~/.cheaphand/AGENTS.md`. A line that is only `@FILE` in one of them stands for that file. Those in `.github/instructions` and `.claude/rules` that are for some files only cost the model a line each, and it reads them when it works on such a file. Of a file longer than 16 KB the model gets about the first 8 KB, up to the end of a section, with the headings of the rest and the line it goes on from, so put what always holds first. `/init` has the model write one.

### What you have set up in Copilot CLI, Claude Code or Antigravity

`/use-config copilot`, `/use-config claude` and `/use-config agy` use what you have set up there here too: its MCP servers, plugins with their hooks and servers, hooks, permission rules, instructions, and the model and mode for new sessions. You see all of it first, above all what starts a program and what would run without asking, and nothing of it is used before you say yes. It stays in step: a server that you add there is here in the next session, and one that is gone there is gone here. Its files are only read. `/use-config` alone lists the three, and `/use-config NAME off` ends it, also in the sessions that are open. In a terminal it is `cheaphand use-config NAME`, and in the settings `use_config`, a list.

- **What is new there** and starts a program, or lets something run without asking, waits until you say yes to it with `/use-config NAME`. CheapHand says so when a session begins.
- **Rules** never go further here than there. One that lets a command run holds only for what stays in your project. Where something that holds commands back there can't be used or understood here, such as a rule for single files, a hook that is a prompt or a file that is broken, the rules that it bears on are left out, and `/use-config NAME` says which and why. `/deny` holds in any case. That program's modes that run things unasked aren't taken over: `/allow` picks yours.
- **Where two have the same name**, your own `mcp_servers` win, then the project's, then your plugins, then the programs in the order in which you turned them on.
- **What a project has** for one of these programs, such as `.claude/settings.json`, needs `/trust` as well, and asks again when it changes.
- **Keys** are read from those files when a server starts, and are neither shown nor kept.

[docs/parity.md](docs/parity.md#the-setup-of-the-other-three) goes through what is used of each and what isn't.

### MCP servers that cost nothing until they are used

A server starts when the model first calls one of its tools, or when you sign in to it, and runs until the session is closed. The model has one tool for all servers, `mcp`, which says in a line what each server has. It looks up there what a tool takes, and calls it there too, so what it was told at the beginning stays the same, and with it the prompt cache. If a server has only a tool or two, they are told as they are, since that is shorter.

CheapHand knows the tools of a server that isn't running from the last time that it ran. One that never ran is started once in the background to see what it has, and ended again.

`mcp_runs` says how they run, and `"runs"` in a server's entry says it for that one:

| | |
|---|---|
| `on_use` | When a session first uses it, one for each session. The default |
| `shared` | When a session first uses it, one for all sessions that have it with the same settings, folder and environment. They share what is in it, such as an open browser: what one session does there, the others see. It ends with the last of them. Servers over HTTP aren't shared |
| `session` | With each session, before it is used |

`/deny`, `/allow`, the permission modes and hooks hold in all three for `SERVER/TOOL`, or for all of its tools with the server's name alone, and each call goes by the session that makes it. A `"description"` in a server's entry is told to the model with its line, which helps it to know when to use it. A model that doesn't manage to look tools up gets all of them whole with `"mcp_listed": true`, in the settings or in [a profile](docs/profiles.md) for that model.

What a project brings is loaded only once you trust it, with `/trust` or `--trust`, because it can start programs and tell the model what to do. When its settings, hooks, MCP servers, tools or plugins are other ones later, or a script in the project that one of them names, after a `git pull` for example, CheapHand names the files and leaves all of those out until you say `/trust` again. What such a script runs in turn isn't looked at, nor one that Git doesn't have, which was made on your machine.

## Plugins

A plugin is a folder with any of the above, in the format of Copilot CLI and Claude Code: a `plugin.json`, and `skills/`, `agents/`, `commands/`, `hooks/hooks.json` and `.mcp.json` beside it. For CheapHand it may bring `profiles/` and `tools/` as well, as [docs/profiles.md](docs/profiles.md) has them. A repository with nothing but skills will do too. All of it works whatever the profile, one of your own included, as long as that one has a tool to read a skill with and names `custom` and `mcp`.

```sh
cheaphand plugin add ./my-plugin      # or OWNER/REPO, or a git address
cheaphand plugin                      # what is there, and what each brings
cheaphand plugin add kit@OWNER/REPO   # one that a marketplace offers
cheaphand plugin add OWNER/REPO:some/folder   # or OWNER/REPO#BRANCH
cheaphand plugin update               # fetch them again from where they came
cheaphand plugin off my-plugin        # keep it and don't load it; on brings it back
cheaphand plugin remove my-plugin
```

Of a plugin that you have in Claude Code or Copilot CLI already, the skills, commands and named agents are here without adding it, for as long as it is on there. Its hooks and MCP servers would start programs, so they wait until you add it here as well, or use all of your setup there with [`/use-config`](#what-you-have-set-up-in-copilot-cli-claude-code-or-antigravity).

`/plugins` does the same in a session: pick a plugin to see what it brings, to switch, update or remove it, and with `/plugins add OWNER/REPO` pick from what a marketplace offers. New sessions have what you changed, and the one you are in after `/plugins reload`. `awesome-copilot` and `claude-plugins-official` are known by name, as in `cheaphand plugin add NAME@awesome-copilot`. [docs/parity.md](docs/parity.md#plugins-of-the-other-two) says what of a plugin isn't used here.

They live in `~/.cheaphand/plugins`. `plugins` in the settings names more folders, and a trusted project's `.cheaphand/plugins` count too. A plugin's hooks and MCP servers run programs as you, so add only what you trust.

## Settings

`/settings` shows them all and changes them, with the keys or the mouse. In the desktop window it is a page with the common ones first and the rest under More settings. The first ones are what new sessions begin with: the model, how hard it thinks, its context, and what runs without asking. `/model`, `/effort` and `/allow` are about the session you are in and change none of that. `/settings KEY VALUE` changes one at once. In a shell:

```sh
cheaphand config                 # every setting, its value and what it is for
cheaphand config model NAME      # the default model
cheaphand config effort default  # back to what it was
```

They are in `~/.cheaphand/config.json`, all optional. Lines you add yourself stay, and a file with a mistake is named and left alone:

```json
{
  "model": "NAME",
  "permissions": "edits",
  "allow": ["bash(npm test:*)", "docs/*"],
  "deny": ["bash(git push:*)"],
  "compact_at": "60%",
  "notify": "away",
  "mcp_servers": {
    "docs": {"url": "https://example.com/mcp", "headers": {"Authorization": "Bearer ${DOCS_TOKEN}"}},
    "db": {"command": "db-mcp", "args": ["--read-only"], "runs": "shared", "description": "The test database"}
  },
  "provider": {"type": "openai", "base_url": "https://example.com/v1", "wire_api": "completions", "api_key_env": "EXAMPLE_KEY"}
}
```

- `NAME:long` as the model means its long context, for one that has it. It costs more; `/model` shows how much it holds.
- `keep_warm` `false` lets the prompt cache go while tools work, and `cache.toml` in the same folder has [its times](#keeping-the-cache-warm).
- `paste_pill` is how many lines a pasted text may have before it shows as [one pill](#long-pastes).
- `theme` is `auto`, `dark` or `light`. In the terminal CheapHand has a background of its own, a dark blue grey or white; `background` `terminal` leaves the one that your terminal has, and `NO_COLOR` leaves out all colors.
- `editor_mode` `vim` gives the message box Vim's keys, `colorblind` replaces green and red with blue and orange, `text_size` is how large the desktop app shows everything but the page with the changes (Ctrl or Cmd with + and - change it), `show_credits` `false` hides [what the session and each turn took](#what-it-used), and `status_command` shows a line of your own at the bottom.
- `profile` and `profile_rules` say which [prompt and tools](docs/profiles.md) a session gets, and `tools` adds tools of the Copilot runtime to all of them by name, such as `web_fetch`.
- `provider` uses a model provider with your own key in place of GitHub Copilot. Name the `model` too, in `models` of the provider the ones `/model` should offer, and `"vision": false` if they don't take pictures.
- `CHEAPHAND_HOME` moves the folder, and `CHEAPHAND_RUNTIME` names another `copilot-runtime`.

## How it is built

| Crate | |
|---|---|
| `protocol` | What passes between the agent and a front end: commands, events, JSON-RPC |
| `core` | The agent: configuration, prompt, skills, plugins, MCP, commands, permissions, sub-agents, sessions, the editable context. No user interface |
| `server`, `client` | Offer the agent over a local socket, and talk to it |
| `view` | What every front end shows and does, whatever it is drawn with |
| `tui` | The terminal window |
| `names` | Where names in code are defined |
| `desktop` | The desktop window, which shows a review with the components of review-base |
| `cli` | The `cheaphand` program |
| `testkit` | A scripted model, and a project to test in |

The Copilot SDK is a client of one native program, `copilot-runtime`, which holds the model connection, sign-in, sessions and MCP. So the runtime has to be installed, and its version is pinned (2.0.16). When the model edits its context, CheapHand stops the turn, replaces the session's history with the edited one and lets the model go on. A provider's private reasoning and the pictures from before the edit are lost then.

```sh
bazel test --config=lint //crates/...     # every check: tests, Clippy, formatting
bazel build --config=release --config=linux_arm64 //crates/cli:cheaphand   # for another system, from any machine
```

There are `macos_arm64`, `macos_x86_64`, `linux_arm64` and `linux_x86_64`; the Linux programs are static. `cargo test` works too. Tests that need the Copilot runtime take it from `$CHEAPHAND_TEST_RUNTIME` and do nothing without it. They use a scripted model, so they need no account and no network. `bazel run //crates/testkit:demo` prints the environment to try the window with that model.

`tools/release.sh` builds and packs a release for each system into `dist/`. It publishes nothing. Windows isn't supported.

Every push to `main` that passes the checks and changes what ships is released, on GitHub and in the Homebrew tap, once its files install and start on Linux. The rules are in `release.toml` and `tools/release-version.sh`.

The desktop window is in `crates/desktop`. On Linux `cargo run -p cheaphand-desktop` opens it, once `cargo build -p cheaphand` has put the program beside it that is its server; it takes a graphics driver for Vulkan and the libraries that `.github/actions/cargo/action.yml` names. `tools/desktop.sh linux` and `tools/desktop.sh macos` pack it.

## License

[MIT](LICENSE). [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) names what comes from others. The Copilot runtime that `cheaphand setup` downloads is a separate program from GitHub, with its own license.
