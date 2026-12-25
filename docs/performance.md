# Speed and size

What a user waits for, and the most it may take. The tests check every limit on every push, with a release build on Linux and macOS and the real Copilot runtime, and a push that breaks one fails. Measured on a 4-core Linux machine.

| | At most | Measured |
|---|---|---|
| First picture, without a server running | 100 ms | 5 ms |
| First picture | 60 ms | 4 ms |
| The session takes messages | 1.5 s, without a sign-in to check | 0.16 s |
| A key, until the terminal shows it | 16 ms | 0.1 ms |
| A key while a long answer is written | 16 ms | 0.3 ms |
| Of one processor, while an answer comes at 1,000 words a second | 20% | 8% |
| Of one processor, the window and the server while nothing goes on | 1% each | 0% |
| What an idle window writes to the terminal | nothing | nothing |
| Memory of the window and of the server | 50 MB each | 11 and 16 MB |
| Prompt and tools in the first request | 2,600 bytes, about 650 tokens | 2,162 bytes, about 540 tokens |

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

A piece of a long answer costs what a piece of a short one does, which has a test of its own. Every picture goes to the terminal as one piece, changes only the cells that differ and never empties the window first, so nothing flickers in a terminal that knows synchronized output, and hardly in others.

The limits are in [the window's tests](../crates/tui/src/tests.rs) and [the program's](../crates/cli/tests/speed.rs). To see the numbers:

```sh
cargo test --release -p cheaphand-tui -- --nocapture a_long_session
cargo test --release -p cheaphand --test speed -- --nocapture
```

The program is 13 MB. Typing works from the first picture on: what is sent before the session is ready waits for it. With GitHub Copilot, the runtime checks the sign-in over the network while a session opens, which adds what the network takes. The Copilot runtime is a separate program with its own needs, about 250 MB on disk.

## The desktop app

What it takes to lay the window out and paint it, up to the graphics card, measured on the same machine while it had other work. The limits are in [its tests](../crates/desktop/tests/speed.rs), and hold for a release build on Linux.

| | At most | Measured |
|---|---|---|
| A key, in a session of 10,000 entries | 16 ms | 6 ms |
| A step of the wheel there | 8 ms | 3 ms |
| A piece of an answer that is a page long | 100 ms | 41 ms |
| A piece of one of 500 paragraphs | 200 ms | 113 ms |
| Showing 2,000 sessions | 60 ms | 22 ms |
| A key, with 2,000 sessions | 16 ms | 6 ms |
| Opening a diff of 60,000 lines | 400 ms | 75 ms |
| A step of the wheel in it | 32 ms | 13 ms |

The whole of a long answer is laid out again for every picture while it is written, which is more than it should be. While a question waits for the user, nothing is drawn, and a window that isn't in front is drawn once a second at most.

```sh
cargo test --release -p cheaphand-desktop --test speed -- --nocapture --test-threads=1
```
