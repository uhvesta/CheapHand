# Intents and the inbox

Your sessions are a tree: any session can have others under it. Each can have an **intent**, which says what it is for. Agents work through those that are ready, and what they need from you comes to the inbox. Until a session has an intent, nothing shows of either.

## Intents

- An intent says what is to be done, why, and what done means ("Done when").
- One that you write by hand is called by its `What:`, or else by when it is done, until you name it.
- A new one is a **draft**. Once it says what done means you can mark it as **ready**. Nothing starts in a draft, however deep.
- One that has others with intents under it is done by doing those.
- They can be moved at any time, and `Draft` takes one back, which stops its agent and those of all under it.

**Finding out.** A session with an intent is a chat like any other. You find out there with its agent what there is to know: it reads, tries and talks things through. Once you know enough, `/intent` has it write the intent. The same agent then does the work, in the same session, so it knows all that was said.

**A tree, step by step.** `/lay-out` in a session makes a tree of what it is for. It goes with you from the top down, and never lays out all of it at once:

1. **The goal.** The agent settles with you what the session is for. Once you agree, that is the intent of this session.
2. **One level.** It says what the goal falls into, a line for each, and makes drafts of those once you agree.
3. **Each of them in turn.** The tree says which one is next. You settle it there or in its own chat, where `/lay-out` does the same.
4. What is too large for one agent falls into pieces only once its own intent holds. All of a level come first.

cheaphand holds to that: an agent can't lay out anything under an intent that doesn't say yet what done means, or where something is still open. Tell it to go on by itself, for a level or for all, and it may. What you add by hand goes anywhere at any time. Nothing starts by itself, `/intents undo` takes back what was laid out last, and what you have changed since stays.

**Instructions for one session alone.** The agent of a session can give one under it instructions of its own, when you ask for that: how that agent is to work. They go behind cheaphand's prompt, or in place of it where the agent says so, and hold for that session and none under it. You see them beside its intent, where you can change them or take them out. Then they are yours, and no agent writes over them. A change counts from the next message. They loosen nothing: what you set yourself, `AGENTS.md` and your prompts go on holding, and the same is asked about. What stands in place of cheaphand's prompt does so from when the session is opened next.

A session that was never opened costs nothing: it has no process and asks no model.

## The tree in the terminal

`/intents` opens it: all your sessions, those with an intent with a sign before them. `·` is a draft, `○` ready, `◐` at work, `?` needs you and `✓` done. `●` stands before an ordinary session that is at work. What a session handed off and got back is one line, which Enter unfolds.

- The arrows go through it and fold, and `/` finds a session by its title.
- Enter opens a session. One with an intent shows its chat with the intent beside it, and Esc goes back. What an agent handed off shows as a chat too, where you can talk to it, and `x` stops it. Any other session takes the place of the conversation, and the one before it goes on.
- The line at the foot has the keys for what is chosen, such as `r` for ready, `e` to edit, `o` for its own instructions and `a` for a new one. Each can be clicked, and `?` shows the rest. `x` puts a session away, and asks first where others stand under it.
- `p` is Run or Pause, `+` and `-` say how many intents agents work on at the same time, `u` takes back what was laid out last, and Shift with an arrow moves an intent.
- In the chat of an intent, Ctrl-X O goes to the intent and back. `/intents ready`, `draft`, `start`, `stop`, `done`, `edit`, `instructions` and `archive` do there what the keys do.

## Agents

With **Run**, an agent takes the first ready one from the top, then the next one. **Pause** starts nothing new, and lets those at work finish.

- How many intents agents work on at the same time stands beside `Run`, and you change it there or with `/intents 3`. If more are at work than you allow, those finish first.
- Each intent has a folder of its own under `~/.cheaphand/spaces`, and its agent fetches what it needs there.
- The agent is told the intent and those above it. It keeps a list of steps, attaches what it makes, and notes work it comes across as a draft behind its own.
- With a credit limit in the settings, what all agents use after **Run** counts together. Once it is reached, those at work say where things stand and stop, nothing new begins, and Run gives them as many again. Without one there is no limit.
- If a sign-in or credits are missing, or the model's provider is in trouble twice in a row, it pauses by itself and says why.
- When the server ends, what was at work is taken up again in the same session. One that it was killed with three times waits for you instead.
- What you stop goes on only when you say so. Its commands in the background end with it, unless you have its chat open.

Only you say that an intent is done, or that it isn't yet and what is missing. When all under one is done, you are asked about that one.

## The inbox

All that waits for you, the latest first, from every session:

- questions, and commands that need your permission, of sessions that you aren't looking at
- changes that an agent sent you for review
- sessions whose agents say that their intent is done, that stopped or that failed
- what a goal or autopilot came to while you were elsewhere

## Where it is kept

In `~/.cheaphand/intents.json`. If that file can't be read, it is kept under another name, the server says so, and nothing is written over it. The items of the todo tree that there was before become sessions with intents by themselves, and their file stays as `todo.json.old`. `cheaphand intents` prints the tree, and with `--json` all that is known of it. [rpc.md](rpc.md) has what a front end asks for.
