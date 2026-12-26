# Speed and size

What a user waits for, and the most it may take. The tests check every limit on every push, with a release build on Linux and macOS and the real Copilot runtime, and a push that breaks one fails. Measured on a 4-core Linux machine.

| | At most | Measured |
|---|---|---|
| First picture, without a server running | 100 ms | 5 ms |
| First picture | 60 ms | 4 ms |
| The session takes messages | 1.5 s, without a sign-in to check | 0.06 s |
| A key, until the terminal shows it | 16 ms | 0.1 ms |
| A key while a long answer is written | 16 ms | 0.3 ms |
| Of one processor, while an answer comes at 1,000 words a second | 20% | 8% |
| Of one processor, the window and the server while nothing goes on | 1% each | 0% |
| What an idle window writes to the terminal | nothing | nothing |
| Memory of the window and of the server | 50 MB each | 12 and 17 MB |
| The same after 200 turns | 50 MB each | 12 and 19 MB |
| Another window on that session, until its end shows | 0.5 s | 0.02 s |
| Opening a session of 3,000 turns again, until its end shows | 0.5 s | 0.1 s |
| Memory of the server then | 35 MB | 21 MB |
| A key after an `@`, in a project of 100,000 files | 16 ms | 3 to 12 ms |
| Prompt and tools in the first request | 3,500 bytes, about 870 tokens | 3,233 bytes, about 800 tokens |

In a session of 1,000 turns:

| | At most | Measured |
|---|---|---|
| Drawing after a key | 1.5 ms | 0.2 ms |
| Drawing after a piece of an answer | 2 ms | 0.3 ms |
| Drawing after a line of a command's output | 2 ms | 0.4 ms |
| A step of the wheel | 1.5 ms | 0.3 ms |
| A step of selecting text past the edge | 3 ms | 0.4 ms |
| Opening everything, or another width of the window | 200 ms | 55 ms |
| Looking for a word | 100 ms | 7 ms |
| Drawing after a line of a long piece of code, in its colors | 2 ms | 0.2 ms |
| Opening a file of 100,000 lines, of which the last 2,000 show | 180 ms | 81 ms |
| A key in the tree of 5,000 sessions | 5 ms | 0.2 ms |

A piece of a long answer costs what a piece of a short one does, which has a test of its own. Only a block that isn't finished is laid out anew with each piece, so one of thousands of lines of code gets fewer pictures a second: drawing takes a fifth of the time at most, and a key still shows at once. Every picture goes to the terminal as one piece, changes only the cells that differ and never empties the window first, so nothing flickers in a terminal that knows synchronized output, and hardly in others.

The limits are in [the window's tests](../crates/tui/src/tests.rs) and [the program's](../crates/cli/tests/speed.rs), and that of the `@` is [beside its code](../crates/text/src/files.rs). To see the numbers:

```sh
cargo test --release -p cheaphand-tui -- --nocapture a_long_session
cargo test --release -p cheaphand --test speed -- --nocapture
```

The program is 13 MB. Typing works from the first picture on: what is sent before the session is ready waits for it. With GitHub Copilot, the runtime looks for the sign-in, for which it may run `gh`, and checks it over the network while a session opens, which adds what these take. With a provider of your own it doesn't. The Copilot runtime is a separate program with its own needs, about 250 MB on disk.

Measured by hand, on the same machine while it had other work:

- With 3,000 sessions, a list of them takes the server 23 ms of a processor, and 48 ms with 3,000 more of Copilot CLI. Only records that changed are read anew.
- With 500 skills from 50 plugins, opening a session takes the server 24 ms. They are read once for each session and not with each turn. The lines that tell the model of them are about 11,000 tokens in every request, so switch off what you don't need.
- In a project of 80,000 files, the first copy of the files for `/undo` takes a second or more. What the model only looks at meanwhile doesn't wait for it.
- On another machine, opening a session in a folder that you name takes less than three ways there and back once `ssh` is in, a message one, and a key none.
- The output of commands that was too long for the model stays for 14 days in `~/.cheaphand`, a gigabyte of it at most, not counting that of the last day.

After 1,500 turns in one session, the window takes 16 MB and the server 29 MB. A second window shows the end of it after 0.1 s.

## Long sessions

A session opens at its end, and that takes the same time however long it is. The server reads the last half a megabyte of its record and shows it, while the Copilot runtime still reads all of it for the next turn. What was said before comes in pages, each asked for long before it is in view, so scrolling up neither waits nor jumps. From Enter in a list of sessions until the last answer shows, with 0.2.415 for comparison:

| | Terminal, no server yet | Before | Terminal | Before | Desktop app | Before |
|---|---|---|---|---|---|---|
| 3 turns | 47 ms | 102 ms | 21 ms | 67 ms | 55 ms | 252 ms |
| 1,500 turns | 43 ms | 489 ms | 21 ms | 477 ms | 63 ms | 625 ms |
| 20,000 turns | 47 ms | 10.6 s | 22 ms | 7.2 s | 63 ms | 11.5 s |

The desktop app is one that was open before the server ran. A picture while scrolling takes the terminal 2 ms, and one in a hundred more than 3 ms. The very begin of 1,500 turns shows 0.15 s after Ctrl-Home. Looking for a word gets all of the session first, and so does copying an earlier answer that isn't here yet.

## Many sessions at once

Sessions share what they need. Up to 16 of them are on one process of the Copilot runtime, which takes about 10 MB by itself, and a session in which nothing happens for a minute lets go of it. From then on it is a file on the disk and about 0.2 MB in the server, or a little more after a very long conversation, and no timer wakes for it. It is back within 40 ms, mostly while the user still types. MCP servers don't hold it: they run in a session of their own that nobody sees, start when they are used, and one that was used goes on while its session rests, with what it has in its memory.

| 100 sessions in one folder | At most | Measured |
|---|---|---|
| Opening all of them at once | 6 s | 0.6 s |
| A first turn in all of them at once | 6 s | 0.4 s |
| Memory of the server and all runtimes, while nothing goes on | 45 MB | 20 MB |
| Of one processor then | 1% | 0% |
| An answer from one that rested | 0.5 s | 0.04 s |
| Memory of the server and all runtimes, while all are at work | 840 MB | 450 MB |
| Runtimes then | 8 | 7 |
| Of a processor's time, for a turn of three commands with 2,000 lines each and a long answer | 0.8 s | 0.15 s |
| Memory while 20 of them have sub-agents three deep | 840 MB | 500 MB |
| Memory after all runtimes were killed at once, until all turns are over | 840 MB | 450 MB |
| The server, after 20 turns more in resting sessions | 2 MB more | 0.8 MB more |
| A window's own memory, and its share of a processor while nothing goes on | 8 MB, 0.5% | 2 MB, 0% |

A thousand open within 9 s, and take 160 MB and no work while nothing goes on. With all of them at work at the same moment it is 4.8 GB, most of it the runtimes'.

[MCP servers](../README.md#mcp-servers-that-cost-nothing-until-they-are-used) come on top once they are used, and what one takes is up to it. For 20 sessions that have two small ones in Node:

| | Processes of servers | Their memory |
|---|---|---|
| Before this | 40 | 274 MB |
| Before one is used | 0 | 0 |
| After each session used one of the two | 20 | 137 MB |
| The same with `mcp_runs` `shared` | 1 | 7 MB |

The runtimes take 45 MB more with 20 servers at work, and 15 MB more with a shared one. One that the server or a runtime left when it was killed is gone a moment later, for one that ends when nobody talks to it any more, as MCP asks.

What the model is told of servers and skills before the first word, in tokens (a quarter of the characters):

| | Before this | Now |
|---|---|---|
| 2 servers with 8 tools | 1,660 | 100 |
| 3 servers with 15 tools | 3,110 | 130 |
| 6 servers with 90 tools | 1,030 | 190 |
| 40 skills with long descriptions | 820 | 400 |
| 100 skills | 2,040 | 990 |

The test also kills all runtimes with `kill -9` while every session runs a command, and then the server. After the first all turns go on by themselves, on other runtimes: a command that ran is told as stopped, and the model hears that it was cut off. A turn whose runtime ends three times may be why, so then it stops with an error. After the second each session has all that was said in it once, and `/retry` goes on with its turn. The limits are in [the test](../crates/cli/tests/many.rs):

```sh
cargo test --release -p cheaphand --test many -- --nocapture
SESSIONS=1000 cargo test --release -p cheaphand --test many -- --nocapture many_sessions
```

## The list of models

`/model` shows its list as soon as it is asked for, in any chat, also after a new start and in a session that rests. All sessions share one list, which is kept in `~/.cheaphand/cache` for each account. Copilot is asked for a new one in the background when `/model` opens, when the first session opens after the server started, and with a message once the list is an hour old. What changed since comes into the open list in place, and `/model refresh` waits for it.

A Copilot runtime goes by the first list that it got for as long as it runs, so a small one is started for each request and ends after it. That takes 0.04 s of a processor's time and 65 MB for as long as GitHub takes to answer, and no session that rests is woken. From Enter to the list, with a Copilot that takes 1.5 s to answer:

| | Before this | Now |
|---|---|---|
| The first time ever | 1.5 s | 0.8 s |
| In a new window | 0.02 s | 0.02 s |
| After the server started | 1.5 s | 0.02 s |
| In a session that rests | 1.6 s | 0.02 s |

## The prompt cache

What a request costs depends most on how much of it the provider still has. A session's requests all begin with the very words of the one before, also after it rested or was opened again: by itself the Copilot runtime leaves out then what a GPT model thought before, and the cache would be lost with that. A new session or a sub-agent in the same folder begins with the same words too, down to the last paragraph, which has the path of its own context. That spares models whose cache goes by the longest common beginning, such as GPT, most of the first request again.

While tools work, [a tiny request](../README.md#keeping-the-cache-warm) keeps it. How long it stays through Copilot, as far as anybody has measured or said:

| Models | It stays | By |
|---|---|---|
| Claude | 5 minutes | [Measured in Copilot CLI](https://github.com/github/copilot-cli/issues/5220) in October 2026; [another count](https://github.com/github/copilot-cli/issues/3808) has first losses 4 minutes after a request began and nothing left after 5 and a half. The runtime says 5 minutes too, and may say an hour |
| GPT-5.6 and later | 30 minutes at least | [OpenAI](https://developers.openai.com/api/docs/guides/prompt-caching), December 2026, and the runtime |
| MAI | 30 minutes | [What the runtime said](https://github.com/microsoft/copilot-sdk/issues/2934) in November 2026 |
| Older GPT, Gemini, Grok, Kimi | Not known | |

Each time it is read it stays that long again. GitHub's own pages speak of 24 hours for OpenAI's models and an hour for most others, which none of these measurements found.

What that is worth, by [GitHub's prices](https://docs.github.com/en/copilot/reference/copilot-billing/models-and-pricing) of December 2026, for a conversation of 100,000 tokens in AI credits:

| Model | To lose it | One request | So many cost the same | Which lasts |
|---|---|---|---|---|
| Claude Opus 5.5 | 48 | 2 | 24 | 1 hour 36 |
| Claude Sonnet 5.5 | 24 | 1 | 24 | 1 hour 36 |
| Claude Haiku 5.5 | 1.15 | 0.1 | 11 | 44 minutes |
| GPT-6.2 Sol | 24 | 1 | 24 | 11 hours |
| GPT-6 Sol | 23 | 2 | 11 | 5 hours |

With only a server left in the background there are at most 3 for a Claude model and 1 for a GPT after each turn, and none once it has run for 15 or 30 minutes.

The answer to such a request comes on top, a few tokens. The copy that it goes out from takes 40 ms to make and is deleted right after, or by the next server if this one is killed, and no timer runs in a session where nothing works. That it finds the cache with a real account isn't tested yet; if it doesn't, the first one is the last, and `/usage` shows what it cost.

## The desktop app

What it takes to lay the window out and paint it, up to the graphics card, measured on the same machine while it had other work. The limits are in [its tests](../crates/desktop/tests/speed.rs), and hold for a release build on Linux.

| | At most | Measured |
|---|---|---|
| Opening a session of 10,000 entries, until its end shows | 1 s | 0.34 s |
| A key there | 16 ms | 6 ms |
| A step of the wheel there | 8 ms | 3 ms |
| A piece of an answer there | 60 ms | 13 ms |
| The same after 80 entries | 60 ms | 9 ms |
| A piece of an answer after 500 paragraphs of it | 32 ms | 9 ms |
| After 3,000 paragraphs | 32 ms | 10 ms |
| Showing 2,000 sessions | 60 ms | 22 ms |
| A key, with 2,000 sessions | 16 ms | 6 ms |
| Opening a diff of 60,000 lines | 400 ms | 130 ms |
| A step of the wheel in it | 32 ms | 6 ms |
| What 200 turns more take of memory | 12 MB | 1 MB |

A long answer is cut into parts where a paragraph ends, and only the parts in view are laid out, so that a piece costs the same however much came before. While a question waits for the user, nothing is drawn, nor for what is written in a session out of view, and a window that isn't in front is drawn once a second at most.

Measured by hand with the program itself, on a graphics driver that is a program: the first picture stands after 0.3 to 0.5 s, and after 1.6 s the very first time. A click on a session of 2,500 turns shows its end after 0.2 s. While nothing goes on, the window takes 0.5% of one processor, for the caret that blinks, and the server 0.1%.

```sh
cargo test --release -p cheaphand-desktop --test speed -- --nocapture --test-threads=1
```
