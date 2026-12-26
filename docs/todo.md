# The todo tree and the inbox

The todo tree holds what you want done. Agents work through it, and what they need from you comes to the inbox. Until there is an item, nothing shows of either.

## Items

- An item has a title and says what done means ("Done when"). It can hold others, to any depth.
- A new item is a **draft**. Once it says what done means you can mark it as **ready**. Nothing starts in a draft, however deep.
- An item that holds others is done by doing those. Agents only take items that hold none.
- Items can be moved at any time, and `Draft` takes one back, which stops its agent.

**Planning.** Each item has a chat in which you find out with an agent what there is to know: it reads, tries and talks things through. Once you know enough, **Fill in the item** or `/intent` there starts the skill `intent`. It proposes what done means and which pieces the item falls into, and nothing of it is in the tree before you add it, changed if you like. If the item comes from a conversation, the agent there can read it.

## Agents

With **Run**, an agent takes the first ready item from the top, then the next one. `At once` says how many may work at the same time. **Pause** starts nothing new, and lets those at work finish.

- Each item has a session of its own, which you can open, read and write to like any other. It works in a folder of its own under `~/.cheaphand/spaces`, inside the folder of the item above it, and fetches what it needs there.
- Its agent is told the item, those above it and its links. It keeps a list of steps, attaches what it makes, and notes work it comes across as a draft behind its item.
- If a sign-in or credits are missing, or the model's provider is in trouble twice in a row, it pauses by itself and says why.
- When the server ends, items that were at work are taken up again in the same session.

Only you say that an item is done, or that it isn't yet and what is missing. When all in an item is done, you are asked about that one.

## The inbox

All that waits for you, the latest first, from the tree and from every other session:

- questions, and commands that need your permission, of sessions that you aren't looking at
- changes that an agent sent you for review
- items whose agents say that they are done, that stopped or that failed
- what a goal or autopilot came to while you were elsewhere

## Where it is kept

In `~/.cheaphand/todo.json`. If that file can't be read, it is kept under another name, the server says so, and nothing is written over it. `cheaphand todo` prints the tree, and with `--json` all that is known of it. [rpc.md](rpc.md) has what a front end asks for.
