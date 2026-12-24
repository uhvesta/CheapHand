# Speed and size

What a user waits for, and the most it may take. Measured on a 4-core Linux machine with a release build; `blood bench tui` measures the drawing again, and the checks fail when starting takes longer than 3 seconds or a piece of a long answer stops costing what a piece of a short one does.

| | Budget | Measured |
|---|---|---|
| First picture, with no server running | 100 ms | 27 ms |
| First picture, with a server running | 50 ms | 7 ms |
| The session takes messages | 1 s, without a sign-in to check | 0.15 to 0.35 s |
| A key, until the terminal gets the new picture | 16 ms | 0.7 ms, also after 60 turns |
| Drawing after a key in a session of 500 turns | 1 ms | 0.04 ms |
| Drawing after a piece of a 100 KB answer | 2 ms | 0.11 ms |
| First picture of a resumed session of 500 turns | 50 ms | 6 ms |
| Terminal UI while a 106 KB answer arrives over 20 s | 1 s of CPU | 0.6 s |
| Copying a project's files before and after a turn, 7,300 files with 230 MB | 0.5 s, beside the model's work | 0.09 s, and 2.9 s the first time |
| Memory of the UI and of the server | 50 MB each | 5 to 11 MB |
| Program | 10 MB | 3.1 MB |

Typing works from the first picture on: what is sent before the session is ready waits for it. With GitHub Copilot, the runtime checks the sign-in over the network while a session opens, which adds what the network takes.

The Copilot runtime is a separate program with its own needs, about 250 MB on disk.
