# Speed and size

What a user waits for, and the most it may take. Measured on a 4-core Linux machine with a release build.

| | Budget | Measured |
|---|---|---|
| First picture, with or without a server running | 50 ms | 5 ms |
| The session takes messages | 1 s, without a sign-in to check | 0.13 to 0.16 s, and 0.5 s the first time |
| A key, until the terminal gets the new picture | 16 ms | 0.7 ms |
| Drawing after a key in a session of 1,000 turns | 1 ms | 0.2 ms |
| Drawing after a piece of a 100 KB answer in that session | 2 ms | 0.3 ms |
| Drawing after a line of a command's output in that session | 2 ms | 0.4 ms |
| Laying all of that session out anew, for another width | 100 ms | 53 ms |
| Memory of the window and of the server | 50 MB each | 9 and 13 MB |
| Program | 20 MB | 12.7 MB |

`cargo test --release -p cheaphand-tui -- --ignored --nocapture how_long` measures the drawing again. The tests that run on every push fail when a piece of a long answer stops costing what a piece of a short one does.

Typing works from the first picture on: what is sent before the session is ready waits for it. With GitHub Copilot, the runtime checks the sign-in over the network while a session opens, which adds what the network takes.

The Copilot runtime is a separate program with its own needs, about 250 MB on disk.
