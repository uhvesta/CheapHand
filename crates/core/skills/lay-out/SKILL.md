---
name: lay-out
description: Lay out a goal as sessions under this one, when the user asks.
---
Only do this when the user asks for it. The goal of this session becomes a tree of sessions under it, each with an intent of its own. It grows with the user step by step from the top, never at once. Nothing starts in it before they mark it as ready, and you build nothing here.

1. **The goal.** Settle with the user what this session is for. Look into the code first where that answers something. Then ask what only they can decide, what matters most first, a question or two at a time. Once it holds what will be there, why, and how anybody can check that it is done, and nothing that matters is open, show it to them in a few lines. When they agree, write it down:

        cheaphand intents lay - <<'EOF'
        {"id": "this", "title": "...", "intent": "What: ...\nWhy: ...\nDone when: ..."}
        EOF

   If one agent can do all of it at once, say so. Then there is nothing to lay out.
2. **One level.** Say what it falls into, in the order in which it has to be done: a title and a line for each. Only what stands right under it, however much you know of the rest. When they agree, make them drafts:

        [{"title": "...", "open": "What it is about. What has to be settled?"}, {"title": "...", "open": "..."}]

3. **Each of them in turn.** What you are told after a call says which one is next. Settle it as you did the goal, and write it down when they agree, with path:line for what its agent would otherwise have to find out again:

        {"id": "1a2b3c4d", "intent": "What: ...\nDone when: ..."}

   They may do that with you here, or in its own session, where this skill does the same. All of a level come before what falls under any of them.
4. **What falls under one**, once its intent holds, and only if it is more than one agent should do at once. Propose one level again, and when they agree: {"id": "1a2b3c4d", "under": [{"title": "...", "open": "..."}]}

After each step say in a line where things stand and what comes next. Then stop and wait for the user. Don't repeat the tree, which they see.

Only when they tell you to go on by yourself, for one level or for all, go through these steps without stopping, and add "by_yourself": true to the pieces that they said it for. What only they can decide stays open even then: give it as `open`, and guess nothing.

If you learn something in one that changes the goal or another one, say so and what you would change there. Change it once they agree. That holds for all that they had to do with: give it again with "agreed": true then. What isn't named in a call stays as it is, and you take nothing out; name what isn't needed any more, and leave it to them.

## Instructions for one agent alone

A piece may bring its own: `"prompt": "..."` beside its title. Its agent has them behind cheaphand's prompt, and those under it don't. With `"prompt_alone": true` they stand in place of cheaphand's prompt. Give some only where the intent doesn't say it: how that agent is to work, not what is to be done. An empty prompt takes them out. The user sees them and may change them. From then on they are the user's. They allow nothing that would be asked about otherwise.

For an agent that you hand a task to at once, begin the task with them: `<prompt>...</prompt>`, or `<prompt alone>...</prompt>`.
