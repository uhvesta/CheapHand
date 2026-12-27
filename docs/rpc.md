# The local server

`cheaphand serve` is the agent without a front end. The terminal UI is a client of it, and a desktop app or an editor can be one too: everything the UI does goes through the methods below.

- **Address:** the Unix socket `~/.cheaphand/server.sock` (or `$CHEAPHAND_HOME/server.sock`). Only the user who started it can open it (mode `0600`), which matters, because whoever can open it can run commands as you. With `cheaphand serve --port N` it listens on that port of the machine's own address (`127.0.0.1`) as well, for a port that you forward yourself. That is off unless you ask for it, wants the [token](#from-another-machine), and is never on another address.
- **Format:** [JSON-RPC 2.0](https://www.jsonrpc.org/specification), one UTF-8 JSON object per line in both directions, with no batches.
- **Lifetime:** the UI starts a server by itself when none runs, with `cheaphand serve --leave`, which exits five seconds after the last client and session are gone. `cheaphand serve` stays until Ctrl-C or `cheaphand stop`. One folder has one server.
- **Protocol:** version 2, in `server.info`. New events, fields and methods can appear within a version, so ignore what you don't know.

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
{"jsonrpc":"2.0","method":"event","params":{"session":"3a4088d6-…","event":"ready","model":"…","effort":"","mode":"chat","permissions":"ask","cwd":"/home/me/project","resumed":false}}
```

A command such as `session.prompt` is answered with `{}` as soon as it is taken. What comes of it arrives as events, and the first of them can come before that answer.

## Server and folders

| Method | Parameters | Result |
|---|---|---|
| `server.info` | | `version`, `build`, `protocol`, `pid`, `sessions` (how many are open) |
| `server.stop` | `force` | `stopped`: without `force` it is `false`, and the server stays, while a session is at work |
| `file.put` | `name`, `data` in Base64 | `path`: where the file was put, `received/NAME` in cheaphand's folder. For a picture of another machine, to name it in a message. It stays for 30 days |
| `folder.github` | `cwd` | `repo`, as `OWNER/REPO`, and `branch`, the one that is checked out if GitHub has it. Both are empty for a folder that is of no repository there |
| `folder.info` | `cwd` | `root`, `trusted`, `has_files` (whether trust would load anything), `skills`, `agents`, `profiles`, `kinds` (the profiles that are kinds of chats to open beside a session) and `commands` (each with `name`, `description`, `path`, which is empty for a profile that is built in), `plugins` (as in `plugin.list`), `mcp_servers` (names), `notes` (what could not be loaded) |
| `folder.files` | `cwd` | `files`: the paths in it that Git doesn't ignore, those that it has before new ones, 100,000 at most |
| `settings.get` | | `path`, and `settings`: for each its `key`, `kind` (`text`, `flag`, `number`, `list`, `object`), `value` as text, `default`, whether it is `set` in the file, `choices` to offer, and `about`. Keys of a provider aren't in it |
| `settings.set` | `key`, `value` as text | the same, after the change. An empty value or `default` takes the setting out of the file. Open sessions keep what they began with |
| `kinds.get` | `cwd` | `dir` (where your own files are), `tools` to pick from (`name`, `about`) and `kinds`: the [kinds of chats](profiles.md#other-kinds-of-chats) and what they go by with some models. Each has `name`, `kind` (its own name, or that of the kind it is for), `description`, `models`, `offered`, `model`, `effort`, `tools`, `prompt` (the text with its placeholders), `without`, `sent` (all that the model is told), `sizes` (about how many tokens each part of that is), `given` (there is something under your own file), `path`, `own` (what your own file says) and `wrong` (why it can't be used) |
| `kinds.set` | `cwd`, `name`, `key` (one of the front matter, or `prompt`), `value` as text, a list with commas | the same, after the change. Without a value it is taken back. It is an error, and nothing changes, if the kind couldn't be used then. Chats that are open keep what they began with |
| `kinds.add` | `cwd`, `name`, `of` (the kind to start from), `models` (optional: what that goes by with these) | the same, with the new one |
| `kinds.remove` | `cwd`, `name` | the same. Your own file goes, so one that is `given` is as it was |
| `folder.worktree` | `cwd`, `name` | `cwd`: the folder of a Git worktree on the branch `name`, beside the repository, and `known`: whether it was there already |
| `folder.trust` | `cwd` | the same, after trusting the folder. Sessions opened from then on load its instructions, skills and MCP servers |
| `runtime.install` | | Fetches the Copilot runtime, about 250 MB, from npm's registry into cheaphand's own folder, and checks that it is the one cheaphand is made for. With one there already nothing is done. The error of `session.open` begins with "The Copilot runtime isn't installed." where this helps |

## Beside a session

| Method | Parameters | Result |
|---|---|---|
| `session.pair` | `session`, `on` | This client gets the events `writing` and `wrote` of the session, or no longer. Nothing is sent or worked out for them while nobody asks |
| `file.read` | `cwd`, `path` | `path`, `text`, `stamp` (what it held, in short) and `gone` for one that isn't there. Only text, of 8 MB at most |
| `file.write` | `cwd`, `path`, `text`, `stamp` as it was read, or empty for a new file | the same after writing. If the file holds something else than `stamp` stands for, it stays as it is: `changed` is `true`, with what it holds now |
| `shell.open` | `cwd` or `session`, `cols`, `rows` | `id`: a shell of the user's own on a terminal of its own. No session and no model hears of it |
| `shell.list` | `session` (optional) | `shells`: `id`, `session`, `cwd`, and `runs`, the program in front if it isn't the shell |
| `shell.watch` | `shell` | Gets what it wrote so far (1 MB at most) and what it writes |
| `shell.write` | `shell`, `data` in Base64 | |
| `shell.size` | `shell`, `cols`, `rows` | |
| `shell.got` | `shell`, `at` | Says how much of it was taken in. A program that writes faster waits for it, for two seconds at most |
| `shell.close` | `shell` | Ends it with all that runs in it. The same happens once no client has it open |

The events, which come like those of a session:

- `writing`: `call`, `tool`, `piece`, the next part of the JSON that the model writes as a call's arguments, before the call is made. `wrote`: `root` and `files`, what a command changed.
- `shell_output`: `shell`, `data` in Base64, `at` (all that was written up to here), and `anew` if it doesn't go on from the last piece. `shell_ended`: `shell`.

## Plugins and skills

What these change holds for the sessions that are opened from then on. An open one keeps what it began with, until it is closed and resumed.

| Method | Parameters | Result |
|---|---|---|
| `plugin.list` | `cwd` | `plugins`, those that are switched off too: `name`, `description`, `version`, `root`, `project` (it comes with the project, which is trusted), `on`, `own` (it is in CheapHand's folder and can be removed), `theirs` (the program that it is set up in, for one that is here by `use.set`), `source` (where it came from, if that is known; only then can it be updated), what it `brings` in words, the names of its `skills`, `agents`, `commands`, `profiles`, `tools` and `mcp_servers`, how many files of `hooks` it has, and what of it is `unused` here |
| `plugin.add` | `source`: a folder, `OWNER/REPO` on GitHub with `:PATH` or `#BRANCH` after it, a Git address, or `NAME@` and any of these for one that a marketplace offers. `cwd` (optional) is where a folder is looked for | `plugin`, as in the list, and `notes`: what its user should know, such as that it runs programs. If `source` is a marketplace, nothing is added, and `offers` has the `name` and `description` of each plugin to pick from |
| `plugin.update` | `name`, or nothing for all | the names of those that were `updated` and of those that are the `same`, and `failed`: why the others are as they were |
| `plugin.remove` | `name` | |
| `plugin.switch` | `name`, `on` | |
| `skill.list` | `cwd` | `skills`, those that are switched off too: `name`, `description`, `path`, `on`, `told` (the model is told of it), `named` (the user can run it by name), `from` (`user`, `project`, `plugin`, `cheaphand`, or the program that the user has its plugin in, such as `Claude Code`) and the name of that `plugin` |
| `skill.switch` | `name`, `on` | |

| `use.list` | | `programs`: Copilot CLI, Claude Code and Antigravity, whose setup can be used here. Each has a `name` (`copilot`, `claude`, `agy`), a `title`, `at` (its folder, or empty where it isn't set up), `on`, and its `parts`: `kind` (`runs` starts a program, `allows` lets something run without asking, `holds` asks or forbids, `words`, and `left`, which isn't used here), `name`, `about` with keys covered, and `new` where the user hasn't said yes to it yet. `waits` is how many are new, and `seen` stands for all that needs a yes as it is now |
| `use.set` | `name`, `on`, and to turn it on `seen`, as it was given with what the user was shown | as `use.list`. If the setup was changed since, nothing is turned on. Sessions that are open stop using what is turned off, and say so in a `note` |

Skills are added with `plugin.add`, for a folder with skills and nothing else is a plugin, and removed with their plugin.

## Intents

What the user wants done, by the sessions it is found out and worked on in, and what waits for them. [intents.md](intents.md) says how it works. A client that asked for it gets the event `intents` whenever it is different, and asks again.

| Method | Parameters | Result |
|---|---|---|
| `intents.get` | | `intents`, `run` (whether agents take what is next), `at_once` (how many may work at the same time), `paused` (why it was paused, if not by the user) and `inbox`. An intent has `id` (of its session), `title`, `text` (what, why and what done means, as lines that begin with `What:`, `Why:`, `Done when:`, `Leave alone:`, `Found:` and `Open:`; without any of those all of it says what done means), `open` (what has to be found out, of one without `text`), `draft`, `laid` (the agent of the session above laid it out, and the user has changed nothing of it), `plain` (an ordinary session that has some under it), `archived`, `parent` (the session it stands under, whose others stand in the order of the list), `stage` (`open`, `working`, `needs_you`, `done`), `why` (`kind`, `text`, `at`, and of a question its `id` and `choices`), `steps`, `from` (the session whose agent noted it), `made` and `ended`. An entry of `inbox` has `title`, `why`, `session`, `chat` (that session's title), and `review` where it is one. The latest is first |
| `intents.add` | `title`, `text`, `open`, `parent`, `before` (the one it is to stand before), all optional | `session`. It is a draft, and nothing starts for it before it is opened or taken up |
| `intents.change` | `session`, `change`: `{"do": ...}` with `title` (`text`), `text` (`text`), `ready` (`under`: with all under it that say what done means), `draft`, `move` (`parent`, `before`), `agree` (it is done), `not_yet` (`text`: what is missing, for the agent, which goes on) or `reopen` | |
| `intents.run` | `on`, `at_once`, `env`, all optional | Has agents take what is next, or no more of it. Those at work finish, also when `at_once` is less than there are. Turning it on also tries again what failed or was stopped |
| `intents.start` | `session`, `env` | Has an agent begin this one, or go on with it, whether the others run or not |
| `intents.stop` | `session` | Stops its agent, and what that has in the background unless somebody watches the session. What was said and done stays |
| `intents.laid` | `session`, `name` | Lays out what the command `cheaphand intents lay` of its agent left for it by this name, and gives `told`, which says to the agent what stands there now |
| `intents.undo` | `session` | Takes back what the agent of this session laid out last, and gives `said`, which says what that came to |

A question in the inbox is answered with `session.answer` or `session.reply`, whether or not the client watches that session.

## From another machine

`cheaphand --host me@box` runs `cheaphand bridge` there through `ssh`. It starts the server if none runs, writes one line with the method `bridge` (its `params` have an `error` if there is no server to be had), and from then on joins its input and output to the server's socket, so the protocol is the same. It gives a `session.open` without `env` the variables that signing in there sets. Skip whatever comes before that line, which may be from the user's profile.

A wire between machines can be cut at any time, so a connection can be made to outlive it. The client's first line on each wire is then:

```json
{"jsonrpc":"2.0","method":"link.begin","params":{"link":"A NAME NOBODY ELSE HAS","got":0,"token":"…"}}
```

| Line | From | Fields | |
|---|---|---|---|
| `link.begin` | client | `link`, `got`, `token` | The connection's name, the same on each wire, how many lines came so far, and the token if this is the port |
| `link.made` | server | `got`, `known`, `version`, `protocol`, `host`, `home`, `folder`, `runtime` | How many lines the server has. `known` is `false` for a name that is new to it. The rest is the server's version, the machine's name, the user's home directory, cheaphand's folder, and whether the Copilot runtime is there |
| `link.ping`, `link.pong` | client, server | `got` | Asked every few seconds. What the other end has needn't be kept any more, and silence means that the wire is dead |
| `link.end` | client | | It leaves for good |

- Both ends count all lines but those of this table, and keep what they sent until the other end has it. After a cut, the client makes a new wire, says `link.begin` with the same name, and each end sends on from the line that the other wants next. Nothing is lost or comes twice.
- The server keeps a client that is away for 30 minutes, with its sessions. If it answers a name that it should know with `known: false`, it has ended or given the client up: begin anew, and open the session with `resume`.
- **The token** is in `~/.cheaphand/token` (mode `0600`), made by the first `serve --port`. Whoever comes by the port has 10 seconds to say `link.begin` with it, and is let go for saying anything else first. The socket wants none.

## The desktop app

The desktop app has a socket of its own, `desktop.sock` in the same folder and for its user alone, with one use: another window has it show a session. That is a line such as

```json
{"show":{"session":"ID","cwd":"/home/me/project","machine":""}}
```

with `machine` as the app calls one of its other machines, or empty. The answer is `{"ok":true,"app":"..."}`, where `app` is the bundle that it runs from on a Mac, and the window comes to the front. Everything else is answered with `"ok":false`: nothing can be sent, begun or changed there. `cheaphand-desktop --session ID [FOLDER]` starts the app with a session.

A session that gets a message goes on although its client leaves right after it, so `/app MESSAGE` opens the session, sends the message, leaves, and has the app show it.

## Moving sessions

A client that is connected to two servers moves a session from one, *A*, to the other, *B*. The servers never talk to each other. The client asks and carries, and every step can be asked again when its answer was lost.

A server whose setting `move_sessions` is off, as it is at first, answers `move.look`, `move.room`, `move.pack` and `move.begin` with the error `3`. What was begun before that comes to its end.

| Method | At | Parameters | Result |
|---|---|---|---|
| `move.look` | A | `session`, `alone` (without the sessions under it), `bare` (without files) | What goes: `sessions`, `roots` (folders, with the state of each repository in them), `asks` (files that only go if they are named), `stays`, `ends`, `needs`, and `busy`: the ids of those at work, which have to be done first |
| `move.room` | B | `going`: that answer | How it would stand there: `no` (why it can't go there, or empty), `roots` (each with its `path` and `how`: `new`, `there`, `beside` or `bare`, and `why`) and `misses`: what isn't on that machine |
| `move.pack` | A | `take` (`session`, `alone`, `bare`, and `files`: those of `asks` that go), `room`, `sessions` (the ids of all that go, without chats beside them) | The parcel: its `id`, `bytes` and `sum`. The sessions are closed for it, and can't be opened before the move is over or dropped. One that is still right is given again |
| `move.begin` | B | `parcel` | `at`: how many bytes of it are there from an earlier time |
| `move.read`, `move.write` | A, B | `id`, `at`, `most` or `data` in Base64 | `data`, or up to where it is there now |
| `move.place` | B | `id`, `room` | Checks the parcel and lays it out: `cwd`, and `notes` for the user. The sessions aren't in the list yet |
| `move.leave` | A | `id`, `session`, `to`: what the other machine is called | Lets go of them: they are archived, and `about` has `went`. It fails if something has changed since they were packed. From here on the move is to be carried through |
| `move.settle` | B | `id`, `session` | The sessions are in the list, and can be opened |
| `move.drop` | both | `id` or `session` | Forgets the move. At B everything is as it was before it. After `move.settle` it only clears up at A |
| `move.back` | A | `session` | Goes on with one that went, as it was then. The other one stays where it is |

## Sessions

Any number of sessions can be open. Up to 16 share a process of the Copilot runtime, and a session in which nothing happens for a minute lets go of it: from then on it takes a file on the disk and some kilobytes of memory. Whatever it is asked next brings it back, which nobody is told of. A client may have several, and several clients may watch one.

| Method | Parameters | Result |
|---|---|---|
| `session.list` | `cwd` (optional), or `beside` (a session's id: the chats beside that one, which no other list has). With `elsewhere` true it has the sessions of Copilot CLI and other programs too. With `near`, a folder, each says how near it is to that | `sessions`, latest first: `id`, `cwd`, `title`, `model`, `used` and `created` (milliseconds of Unix time; `created` is 0 where nobody wrote it down), `ago` (milliseconds), `open`, `working`, and for one made from another `from` (its id), `how` (`fork`, `rewind`, `agent` or `handed`) and `at` (the message it stops before). For one that was `handed` off, `call` is the call that did. `left` marks one that a rewind left. One of another program has `kept_by`, the name of that, and a copy of one has `how` `copilot`. `cant` says why one can't be opened. `near` is 2 for one of the folder asked from and 1 for one of its repository |
| `session.find` | `text` | `sessions` in which that was said, at most 50, the last used first: `id`, and `text`, the place in one line |
| `session.delete` | `sessions`, a list of ids and optionally `force` | Deletes them with all that was said in them, and with the folder that was made for them once nobody else works there. Without `force` it says no, and what would be lost, if something in that folder is nowhere else. One that is at work or that somebody else has open can't be |
| `session.losses` | `sessions` | `folders`: those that would go with them, and `losses`: what is in them and nowhere else |
| `session.archive` | `session`, `on` (default true), `force` | `sessions`: all that were put away with it, or came back. Nothing is done, and `busy` has their titles, if some are at work or wait for an answer and there is no `force`. With it they are stopped |
| `about.change` | `session`, `change`: `{"do": ...}` with `stand` (`standing`: `open`, `shelved`, `done`), `pin` (`on`), `unread` (`on`), `tag` (`tag`, `on`), `move` (`parent`: an id, or `-` for the top), `link` (`session`, `label`), `unlink` (`session`), `attach` (`target`: a link or a full path), `detach` (`id`), `prompt` (`text`, `alone`: instructions for its agent alone, behind cheaphand's prompt or in place of it; without a text there are none any more), `looked` (`id`: a review that was looked at) or `dealt` (`id`, `on`: its user is through with that review, or with `false` isn't after all; it is open again too once it is sent again. The inbox has those that nobody is through with) | What is kept about the session now, which `session.list` has as `about`. It is for people: the model gets none of it but `prompt` |
| `session.look` | `session`, `on` | Says that the user has the end of this session before their eyes, or no more. That makes it a read one. A turn that ends while no client has said so makes it unread: `about` has `unread`, since when, and `turns`, how many are over since |
| `pull.read` | `url`, `again` | A pull request on GitHub, read with the sign-in that `gh` has: `about`, `title`, `head`, `diff`, the description as `body`, `by`, the branches `branch` and `base`, and `commits` (each with `sha`, `by`, `at` and `subject`). What was read before is kept unless `again` |
| `pull.list` | | The user's own pull requests that are open, `mine`, and those that wait for their review, `reviews`: each with `name` (`owner/repo#142`), `title`, `by`, `draft` and how long `ago` it changed, in milliseconds |
| `pull.look` | `session` | `pull`: the pull request that the session was opened for, as it is on GitHub now. `newer` is how many commits its checkout lacks. The server looks by itself when the session opens and every five minutes while somebody watches it, and says so with the event `pull` |
| `pull.update` | `session` | The same, once the checkout has all that is new. It fails where that would lose something: changes that aren't committed, or commits of its own where the author wrote theirs anew |
| `pull.post` | `session`, `text`, `notes` (each the `id` of a comment and its `text`) | Puts a comment on the whole on GitHub, a review with comments on lines, or both, and gives its `url`. Nothing else here writes to GitHub: a front end shows the user every word first |
| `review.list` | `cwd` | `checkouts`: the Git checkout that the folder is in, or those up to three folders below it |
| `code.names` | `root`, `get`, `over` | Where names in the code of a checkout are defined. `get` is `names`, for the names in the files `paths` with their places; `uses`, for the lines that use the definition at `path`, `line` and `col`; or `symbols`, for all definitions by name, with those that uh knows if `uh` is true, and with why it told nothing if the file `about` is in one of its languages. `over` holds files that are to be taken as other than on the disk, by path: their text, or null for one that isn't there. The code is read on the first question, in a process of its own that ends 5 minutes after the last. A tab counts as four spaces |
| `review.diff` | `root` | `diff`: all that a checkout changed since its branch left the main one, with what isn't committed and new files; the names `branch` and `base`, and `commits` as in `pull.read`. Comments move to where their lines are now |
| `review.read` | `session`, `id` | The same for a change that the session's agent sent for review, which is an attachment in `about`, of the `kind` `review`. `kept` is there when its checkout or branch is gone, and it is shown as it was sent. In `about`, `rb` has the `number` and the `link` of the pull request that it is in review-base, if it is there |
| `notes.list` | `session` | `threads`: the comments on lines of the changes, each where its line is now. A thread has `id`, `root` (its checkout, or empty for that of the session), `at` (`file`, `side`, `line`), `code`, `gone`, `said` (each with `agent`, `text`, for an answer where the agent `changed` something, and `by`: the [kind of chat](profiles.md#other-kinds-of-chats) that said it or was asked, where that isn't the session's own agent) and `stands`: `unsent`, `sent`, `answered`, `open` (the turn ended without an answer) or `resolved`. `rb` is there where review-base has the thread too, and marks what was `said` there: that is sent by itself. `with` is there while another kind of chat has it, `chat` is that chat, and `waits` says that something else in it still waits to be sent |
| `notes.change` | `session`, `change`: `{"do": ...}` with `add` (`root`, `at`, `code`, `text`), `reply` (`id`, `text`), `resolve` (`id`, `on`) or `remove` (`id`, of one that wasn't sent) | The same. They are kept with the session, and nobody but its clients sees them until they are sent. A text that begins with `@KIND`, such as `@ask why?`, goes to a chat of that kind at once, and its answer comes into the thread. With `@! KIND` it is an error where there is no such kind |
| `notes.send` | `session`, `only` (an id, optional) | The same. The agent gets one message with all that wasn't sent yet, at its next step if it works. What it answers comes into the threads. A session that isn't open takes none, and they stay unsent |
| `session.export` | `session`, `path` or `inline` (both optional) | `path`: the Markdown file that was written. A file that is there already is never replaced. With `inline` no file is written, and the answer has its `text` and a `name` for it |
| `session.open` | `cwd`, or `resume` with a session's id. With neither, a new session works where its `parent` does, or in an empty folder that is made for it. Optional: `pull` (a pull request on GitHub, by its link or as `owner/repo#142`, that is checked out for the session, which works in the checkout; the answer comes once it is there), `parent` (the session it stands under), `model`, `effort`, `mode`, `permissions`, `allow`, `ask` and `deny` (lists of rules for this session), `dirs` (more folders that belong to the work), `agent` (a named agent whose instructions the session follows), `profile` (the [profile](profiles.md) to go by, in place of the settings or of the one it had), `most_turns` (how often autopilot or a goal may go on), `most_credits` (how many AI credits it may use for that), `unattended` (nobody is there for the model's questions), `beside` (the session that it is a chat beside: such a one is in no list, reads what is said there from a file, and is not heard of there; the one there is opens again), `side` (the kind of chat: `side` for questions, `intent` to work out the intent, or another), `like_model` and `like_effort` (what it begins with where neither the kind nor anybody else says), `anew` (another such chat in place of the one there is), `env`. | `session`, `joined`, and `intent` for one that has an [intent](#intents) |
| `session.leave` | `session` | Stops this client's events. A session nobody watches finishes its turn and is then closed |
| `session.close` | `session` | Stops its work and closes it. While another client watches it, that is the same as `session.leave` |

- `resume` takes up a saved session, with its earlier messages as events before `ready`. A message that the model hadn't read when the session was closed is among them, and goes along with the next one. For a session of Copilot CLI it makes a copy and opens that; `session` in the answer is the id of the copy, and nothing is changed in the original. If it is open already the client joins it (`joined` is `true`) and gets everything that happened there so far, a question that waits included; `past` says how many events that is. `turns` says how many turns are over that nobody has seen, and `works` for how many milliseconds the one that runs has gone on.
- `env` is an object of environment variables for the session: its commands get it, and the sign-in is looked for in it (a token, or `gh` on its `PATH`). Without it the server's own is used, which is seldom what a user expects.
- With `last` only the end of what was said comes as events, with so many things of it at least (`0` for about two windows full), and the rest in pages. `before` in the answer says how many things there are further up; `session.earlier` has them. A session that isn't open yet is answered at once: its end is read from the runtime's file while the runtime still starts, and `glance` says so. `ready` comes once the session takes messages, after what the file didn't have yet. Until then `before` may be `0` though there is more, which `earlier` tells, and it does too where the runtime says something else than the file. A server that doesn't know `last` sends everything, and one that isn't asked for it does, too.
- Closing the connection leaves every session it watched.

Commands all take `session`:

| Method | Parameters | What it does |
|---|---|---|
| `session.prompt` | `text`, `queue` | Sends a message. While the model works, it reaches the model at its next step, or with `queue` once the turn is over. Until then it waits, and another one joins it. A picture named as `@PATH` in it (`@"PATH"` with spaces) is sent along. A long text that was pasted stands in `text`, here and in every event with it, as `<pasted lines="60">`, a line end, the text, a line end and `</pasted>`, where `lines` counts the line ends in the text and one more, so that its end is found by counting. The model gets it like that, or of one with more than 40,000 characters its beginning and the path of a file with all of it |
| `session.earlier` | `before` (from the answer to `session.open`, the event `earlier` or the page before), `size` (optional: about how many bytes) | The answer is a page of what was said before that: `events`, each as the event itself would have in its `params`, but for the `session`, and `before` for the next page, or `0` where there is none. Once the session has ended it is an error. A page begins with a message, an answer or a tool call, and has all that belongs to its calls, also what came of them after it |
| `session.unqueue` | `id` | Takes away something that waits |
| `session.take_back` | `id` (optional) | The same, and `taken_back` brings its text to the client that asked. Without `id` it is what the user said last |
| `session.later` | `line`, `then` (commands, each with its `method` without `session.`, optional) | Does something once all that was said before it is done: the commands in `then`, or without any, `due` tells the client that asked to do it. `line` is what the list shows |
| `session.done` | `id` | Says that what was due is done. Nothing after it goes on before that |
| `session.force` | | Goes on with what waits right now: the turn is stopped with its commands, and so is a summary that is being written. Sub-agents go on in the background. This, `take_back` and `unqueue` also work in a session that an agent handed off, while it works for that one |
| `session.run` | `name`, `args` | Sends the message that a command of `folder.info` stands for. `intent` in a chat of that kind starts the skill of that name: its answer has the spec, which becomes the `draft` of the session's intent. In a session that has an [intent](#intents) it becomes that |
| `session.answer` | `id`, `decision` (`once`, `always`, `deny`), `feedback`, `rule`, `keep` | Answers a `permission` event. `feedback` goes to the model with a refusal. With `always`, `rule` is what runs without asking from now on, one rule on each line, and `keep` says for how long: `session`, `project` or `user` |
| `session.reply` | `id`, and `text`, or `filled` where the question has `fields`: by the `key` of each its answers, as a list of texts. `how` is `decline` or `cancel` where there is no answer; the agent hears which | Answers a `question` event |
| `session.abort` | | Stops the turn and every command it runs, but those in the background |
| `session.wrap_up` | | Has the agent say where things stand and stop, as when its credits are used up |
| `session.shell` | `command`, `share` | Runs a command for the user. With `share` the model gets it and its output with the next message |
| `session.background` | `call` | Moves the command of this tool call into the background |
| `session.kill` | `id` | Ends one command, in the background or not: `id` is that of the `tasks`, or of its `tool_start`. The turn goes on, and the model hears that its user did that |
| `session.mode` | `mode` (`chat`, `plan`, `autopilot`) | How it goes about a message |
| `session.permissions` | `mode` (`ask`, `edits`, `auto`, `all`, `never`) | What runs without asking |
| `session.yolo` | `on` | The same with `all` or `ask`, for a front end that knows no more than that |
| `session.rule` | `verdict` (`allow`, `ask`, `deny`), `rule`, `keep`, `remove` | Adds a rule, or takes one away |
| `session.rules` | | Asks for a `rules` event |
| `session.goal` | `text` | Works toward it until a check finds it met. Without `text`, gives the goal up |
| `session.intent` | `to` (`pin`, `unpin`, `clear`, `back`, `draft`), `text` | What the user wants of the session. `pin`: the agent hears it once, has it put back word for word after a summary, and gives it to sub-agents; without `text` the draft is pinned. `unpin`: it stays where it stands, and nothing more is done with it. `clear`: the agent hears that it no longer holds. `back` takes the last change back. `draft` keeps `text` to be pinned later |
| `session.resume` | | Goes on with a goal that is paused |
| `session.retry` | | Goes on from where the model failed. A message that never reached the model is sent again, and nothing that was done is done twice |
| `session.btw` | `text` | Asks on the side: the model sees the conversation, and the conversation not the question. An `aside` event has the answer |
| `session.schedule` | `text`, `seconds`, `once` | Sends `text` every so many seconds, or once after them |
| `session.unschedule` | `id` | |
| `session.models` | `listing` (optional) | Asks for a `models` event. All sessions share one list, which is kept on disk. `once`, which it is by itself, tells it as it is known, or as soon as it is. `twice` tells what is known at once, with `more`, and then what Copilot says now, unless what is known is less than a minute old. `new` tells it only once Copilot was asked again |
| `session.quota` | | Asks for a `quota` event: what the account has used |
| `session.usage` | | Asks for a `spending` event: what this session used, part by part |
| `session.model` | `id`, `effort` (optional) | Changes the model. `:long` behind the `id` means its long context |
| `session.compact` | `focus`, `with`, `label`, `from`, `to`, `show` (all optional) | Puts the conversation aside, with a summary that keeps what `focus` says, or with the text `with`, in its place. `from` and `to` are messages of `points`: the part begins with the one and ends before the other. With `show` the summary is only written, and comes as `draft` |
| `session.read_pill` | `id` | What a pill holds, answered by `pill_read` |
| `session.checkpoints` | | Asks for a `checkpoints` event: the summary of each compaction |
| `session.uncompact` | `id` (optional) | Puts back what a pill holds, or the last one |
| `session.context` | | Asks for a `context` event: what fills the context |
| `session.rename` | `title` | |
| `session.points` | | Asks for a `points` event: the messages to go back to |
| `session.stir` | | The user is about to say something. A session that let go of its runtime gets it back now, so the message doesn't wait for that |
| `session.fork` | `at` (optional) | Copies the conversation, all of it or up to before the message `at`. A `moved` event names the copy |
| `session.plan` | `at` | Asks for a `plan` event: what going back would do to the files. `at` is a message, or `back` for the last rewind |
| `session.rewind` | `at`, `talk`, `files`, `mine` | Goes back to before the message `at`. With `files`, the files become what the last plan for `at` said, but not those marked `mine` unless `mine` is true. With `talk`, the conversation goes on in a copy that a `moved` event names |
| `session.diff` | `turn`, `since` | Asks for a `diff` event. With `since` it has what came after the turn too, and with no `turn` then all that the session changed |
| `session.add_dir` | `path` | Another folder that belongs to the work |
| `session.mcp` | | Asks for an `mcp` event: the MCP servers and how they are |
| `session.mcp_login` | `name` | Signs in to a server that wants it: a `device` event has the address |
| `session.mcp_switch` | `name`, `on` | Turns a server on or off for good, in every session, or with an empty `name` all of them. The settings `mcp_off` and `mcp` keep it |
| `session.login` | | Signs in to GitHub Copilot: a `device` event, then `signed_in` |

## Events

Each is a notification `event`, whose `params` have `session` and `event`, the name, besides these fields:

| Event | Fields | |
|---|---|---|
| `ready` | `model`, `effort`, `mode`, `permissions`, `cwd`, `resumed`, `lent` | The session takes messages. `lent` names those of `model` and `mode` that are so because another program's settings say it, and is left out where none is |
| `user` | `text` | A message was sent, by any client |
| `sent` | `at` | When that was, in milliseconds of Unix time |
| `busy`, `idle` | `aborted` (of `idle`) | The model's turn begins and ends |
| `delta`, `thinking` | `text` | Pieces of the answer and of the model's reasoning |
| `earlier` | `before` | For a client that asked for `last`: what it was shown of the past is not it, or wasn't there. It goes, and what comes next takes its place, with so many things before it |
| `answer` | `text` | The whole message that the `delta`s before it made |
| `again` | | The model broke off and is asked again: the `delta`s since the last `answer` are void |
| `tool_start` | `id`, `tool`, `args` | A tool call; for `bash`, `args` is the command. The tool `!` is the user's own command |
| `tool_output` | `id`, `text` | A piece of its output |
| `tool_end` | `id`, `ok`, `output`, `ms` | Its result, whole, in place of the pieces |
| `permission` | `id`, `call`, `tool`, `detail`, `why`, `suggest`, `edits` | The turn waits for `session.answer` with this `id`. `call` is the tool call's id, `why` says why this is asked where it isn't plain, and `suggest` are rules that together would let it through. `edits` is true when it only changes files of the project, which the mode `edits` lets run |
| `settled` | `id`, `allowed` | That question is answered, perhaps by another client |
| `question` | `id`, `text`, `choices` (each a `label` and `about`, and a `value` where that is what to answer with). Several at once, or one that takes more than words or one choice, has `fields` in place of `choices`, each with `key`, `title`, `about`, `kind` (`text`, `several`, `yes_no`, `number` or `whole`), `choices`, `own` (something else can be written too), `must`, `preset`, `least`, `most` and `format`. `server` is the MCP server that asks, if it isn't the model | The model or a server asks the user something, and the turn waits for `session.reply` |
| `answered` | `id`, `text` | That question is answered |
| `usage` | `context`, `limit`, `compact_at`, `input`, `output`, `cached`, `millicredits`, `requests`, `untold` | Tokens in the context now, the most it can hold, where it is summarized, and this session's totals. `millicredits` are thousandths of an AI credit, as far as Copilot told them: of so many `requests`, `untold` had no cost told |
| `spent` | `turn`, `used` (a tally) | What was used since the message `turn` of the user's, without what summaries took. It comes again when more is used, by work in the background too |
| `spending` | `spending`: `turn` and `session` (each with `talk`, `agents`, `compacting`, `checks` and `warming`, a tally each), `beside` (`session`, `title`, `how`: the kind of chat), `models` (`model`), `agents` (`call`, `above`: the call of the sub-agent that started it, `task`, `model`), `under` and `below` (how many sessions are under this one in the tree, and the tally of them all), `own_provider`, `partly` | The answer to `session.usage`. `session` is without `beside`, and `partly` says that the session is older than this count |
| `quota` | `list` of `name`, `used`, `limit` (0 for none), `left` (percent), `resets` (a date) | |
| `queue` | `list` of `id`, `text`, `what` (`is`: `step`, a message for the next step, `message`, one for when the turn is over, `command`, or `model` with `model` and `effort`), `comes` (it came by itself, as from a schedule); `held` | All that waits, in its order, whenever that changes. `held` says that it stays after a stop or a failure until the user says something. `user` comes once the model has a message, not before |
| `taken_back` | `to`, `id`, `text` | What that client took back. Without `text` it was too late, and the model has it. Only the client that asked gets it |
| `due` | `to`, `id`, `line` | It is this command's turn. Only the client that asked gets it |
| `unsaid` | `text` | This message of the user's was taken back just as it went in, and the conversation is as if it hadn't been said |
| `title` | `text` | |
| `models` | `list` of `id`, `name`, `context` (what it holds by itself), `long` (what it holds with long context, or 0), `long_in` and `long_out` (how much dearer that is, such as `2x`), `efforts`, `effort` (its own), `cost` (such as `0.33x`), `off` (turned off for the account), or `failed`: why they can't be had. With `more` that is what was known before, which may be nothing, and another one follows | |
| `changed` | `turn`, `files` | Files that a turn changed, each with `path`, `kind` (`added`, `deleted`, `changed`), `add` and `del` (lines) |
| `diff` | `turn`, `since`, `text` | Those changes as Git writes them |
| `intents` | | Something in the tree of intents or the inbox is different. It belongs to no session, and only clients that asked for it with `intents.get` get it |
| `notes` | `threads` | The comments on lines of the changes, all of them, whenever one is different, and when a session that has some is opened |
| `points` | `list` of `id`, `text`, `files`; `back` | The user's messages, oldest first. `back` says what of the last rewind can be taken back: `talk`, `files`, `both` or nothing |
| `plan` | `at`, `files`, `left`, `why` | What would happen to the files; `mine` marks one that also changed outside the turns. `left` can't be put back. `why` says why there are no copies |
| `moved` | `to`, `how` (`fork`, `rewind`, `back`), `text` | The copy is the session `to`, for the front end that asked to open with `resume`. The old one stays as it is. `text` is the message a rewind went back to |
| `model_changed` | `id`, `effort`, `waited` | With `waited` it was asked for a while ago |
| `mode` | `mode`, `permissions` | Either has changed |
| `rules` | `list` of `verdict`, `rule`, `keep`, and `from` for one that is another program's | The rules in force |
| `pull` | `pull` (`name`, `title`, `base`, `state`, `head`: the commit that the checkout has, `latest`: the one on GitHub, `newer`, `rewritten`) | The pull request that the session was opened for, when it is opened and whenever something is new |
| `intent` | `text`, `state` (`none`, `pinned`, `held`, `cleared`), `draft` | |
| `goal` | `text`, `state` (`on`, `paused`, `met`, `impossible`, `off`), `turns`, `why` | |
| `landed` | `how` (`done`, `blocked`, `limit`, `failed`, `credits`), `why` | Autopilot stopped going on by itself. With `credits` the limit in the settings was reached, whatever way it works in |
| `aside` | `question`, `answer` | |
| `schedules` | `list` of `id`, `text`, `seconds`, `once`, `due` (milliseconds from now) | |
| `agent` | `call`, and as far as it is known `title` (a few words on what it is for), `name` (the named agent that it works as), `model` and `used` (a tally, as in `spent`) | More on the sub-agent that this `tool_start` began. It comes again with every request that it makes, and the latest one holds |
| `tasks` | `list` of `id`, `call` (the `tool_start` that began it), `command`, `status`, `ms`, `log` (the file its output goes to; empty for a sub-agent) | The commands and sub-agents in the background |
| `mcp` | `list` of `name`, `status` (`unused`: it starts when a tool of it is called, `connected`, `failed`, `needs-auth`, `pending`, `disabled`), `error`, `tools`, `off` (the user turned this one off by itself); and `off`, with which all are off | Also comes unasked, when the user turned some on or off elsewhere and the session has them running |
| `context` | `parts` (each a `name` and `tokens`), `loaded` (the same, for each piece that goes with every request, estimated), `limit`, `compact_at`, `profile` | The profile is the one that the session keeps |
| `context_edited` | `before`, `after` | The model edited its own context; tokens, estimated |
| `compacting` | | The conversation is being summarized |
| `uncompacted` | | It is not any more, and stays as it is |
| `pill` | `id`, `label`, `before`, `after`, `text`, `n`, `used`, `place` | A part of the conversation was put aside. `text` stands for it; `n` is the number of its checkpoint, and `used` a tally of what the summary took; `before` and `after` are tokens. `place`, when it happens now, says after how many messages and pills it stands, and before how many |
| `pill_read` | `id`, `events` | What it holds, as it happened |
| `checkpoints` | `list` of `n`, `label`, `text`, `before` | The summary of each compaction as the model has it, the oldest first. Its parts may stand between tags such as `<next_steps>`, and its title in `<checkpoint_title>` |
| `pill_gone` | `id` | What it held is back in its place |
| `draft` | `text` | A summary to look over |
| `compacted` | `before`, `after`, `summary`, `n`, `used` | The runtime summarized by itself, because a single step ran far past the limit |
| `device` | `url`, `code` | Where to sign in, and the code to enter there |
| `signed_in` | `login` | |
| `note` | `text` | For the user to read |
| `error` | `text`, `way` | The same. `way` is what the user can do about it: `retry`, `login`, `model` or `compact`. After each of them `session.retry` goes on |
| `stopped` | | The session is closed |
| `unheard` | `commands`, each with its `method` and fields | After `stopped`, to the client that gave them: messages and the like that came while the session was ending. They are for the session once it is opened again |

**What was used.** A tally has `requests`, `untold` (how many of them had no cost told), the tokens `input`, `output` and `cached` (of the input), and `nano`, billionths of an AI credit. What isn't there is 0. Where all requests are untold there is no cost to show, and it isn't 0. In a list its fields stand beside the others.

**Sub-agents.** An event with a field `agent` is a sub-agent's: `tool_start`, `permission` and the rest mean the same, one level down. `agent` is the `id` of the `tool_start` with the tool `agent` that began it, so a front end can show its work there. That `tool_start` may itself have an `agent`: a sub-agent that `agent_depth` lets start others, to any level, and each ends before the one that began it. It is also a session of its own ([below](#sub-agents-and-other-sessions)). Its questions are answered with `session.answer` like any other. The output of its commands isn't replayed to a client that joins later.

## Errors

`code` is JSON-RPC's: `-32700` for a line that isn't JSON, `-32601` for an unknown method, `-32602` for bad parameters, `3` for something that is turned off there, and `1` for anything else, with a `message` a user can read.

In Rust, the crate `cheaphand-client` is a client, `cheaphand-protocol` has every method and event as a type, and `cheaphand-view` keeps what a front end shows of a session.

## Sub-agents and other sessions

The model's tool `agent` hands something off to a sub-agent. That is a session of its own, which
stands under the one that handed it off (`how` is `handed`), and works on that one's engine until it
has given its result. `child {call, child, title, handed: true}` says which session a call began.

All it does comes to the session that handed it off with `agent`, the id of the call:

- `session.say {agent, text}`: to a sub-agent. While it works it hears it at its next step;
  afterwards it goes on with its conversation, and whoever started it isn't told.
- `session.report {agent}`: tells whoever started it what the sub-agent said last. With the
  sub-agent's own id as `session`, no `agent` is needed.
- `session.within {agent, command}`: does something with what waits for it while it works: `command` is `take_back`, `unqueue` or `force`, with its `method` and fields.
- `session.halt {agent}`: stops it, and those under it. Whoever started it goes on, and hears that
  its user did that.

It can also be opened by its own id, and then the same comes without `agent`. While it works,
`session.prompt` there is a message at its next step, `session.take_back`, `session.unqueue` and
`session.force` do with it what they always do, `session.abort` stops it, and
`session.answer` answers what it asks. Anything else is refused until it is done. One that has given
its result goes on by itself, as any session does, once somebody opens it or writes in it: a client
that watched it work gets `stopped` and `unheard`, and opens it again.

One that nobody but agents ever used goes to the archive once the next turn that its parent's user
began is over, and is deleted with its parent. `about.wrote` says that the user wrote in one, and that
keeps it. An agent can put away what it handed off or started with `cheaphand sessions archive`,
which says why if that isn't possible.

Other sessions are independent of each other, and their place in the tree (`about.parent`) connects
nothing. `session.open` with `parent` makes an empty one under that session, and without `cwd` it
works in the same folder. When its user asks for it, the agent can also start a session, tell one
something or read one, with `session` in the tool `agent`. Each time that is a `permission` with
the tool `session`, unless the permission mode or a rule lets it happen. `child {call, child,
title}` says which session a call started. In the session that is told something it shows as
`told {from, title, text}`; that is no message of the user's, and in the turn it leads to, going on
to a further session always asks. Nothing comes back by itself: no answer, no usage, no stop.

Whoever asked for `session.list` gets the event `sessions`, with an empty `session`, whenever that list says something else. The same people get `settings` when a setting was changed.
