---
name: intent
description: Make a short spec of what was found out in an intent chat, for the agent that builds it.
disable-model-invocation: true
---
The user thinks that the two of you know enough. Write down what this conversation has established, as a spec for the agent that builds it. That agent has heard none of this, so the spec has to stand by itself.

These lines, in this order:

    What: What will be there that isn't now, in a sentence or two.
    Why: The problem it solves, and for whom.
    Done when: What anybody can check to see that it is done.
    Leave alone: What mustn't change, and what was decided against.
    Found: The facts that the builder would otherwise have to find out again, and the files to begin with. Name code as path:line.
    Open: What nobody has settled yet, and what depends on it.

- Write only what the user said or agreed to, and what you saw in the code or by trying it. What you only suppose belongs under Open.
- Leave out a line that has nothing to say. Never write "None" or "Not known yet".
- Use as few words as it takes, under 200 in all. Where a line has several points, put each on a line of its own that begins with a dash.
- Say how to build it only where that was decided here.
- If there is a spec already, bring it up to date. Keep the words that still hold, above all those that the user wrote, change what has changed, and take out what is settled or no longer true.
- Don't look further now. Only make sure that a path you name is right.
- If it isn't clear yet what is wanted, write no spec. Say in a sentence what is missing.

For an item of the todo tree, Done when is its outcome. Where the work is more than one agent should do at once, propose the smaller items that it falls into, in the order to do them, each with an outcome that can be checked by itself.

Before the spec, say in a sentence what is still open or what you changed. Don't repeat the rest.
