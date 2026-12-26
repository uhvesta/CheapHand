---
name: intents
description: Lay out a goal as a tree of sessions under this one, each with an intent of its own, once the user asks you to break it up or to make a tree of it.
---
Only do this when the user asks for it. Each piece becomes a session under this one, which is a draft. Nothing starts in a draft. An agent works through a piece in its own session, in a folder of its own, once the user marks it as ready.

Look into the code first where that decides how it falls into pieces. Break the goal up until each piece is something that one agent can do at once. Go as deep as it takes, and no deeper. Put them in the order in which they have to be done.

There are two sorts, and you say which each one is:

- It is clear what done means. Give it an `intent`: what will be there, how anybody can check that it is done, and what its agent would otherwise have to find out again, with path:line. A line `Done when:` says how to check it.
- It isn't clear yet, so the user finds that out first, in the session's own chat. Give it `open` and no `intent`: what you know so far in a sentence or two, and what has to be settled. Don't guess an intent to be done with it. Don't break up what depends on the answer.

    cheaphand intents lay - <<'EOF'
    [
      {"title": "A clear piece", "intent": "What: ...\nDone when: ..."},
      {"title": "One that isn't clear", "open": "What is known. What has to be settled?"},
      {"title": "One that falls into others", "intent": "Done when: ...", "under": [{"title": "...", "intent": "..."}]}
    ]
    EOF

What came of it is told to you right after, with an id for each. To go on with that tree later, name one by its id: {"id": "1a2b3c4d", "under": [...]} adds to it, and a title, an intent or an open beside the id changes it. What isn't named stays. What the user had to do with is theirs: say what you would change there and wait for their yes. You take nothing out; name what isn't needed any more, and leave it to them.

Then say in a sentence or two what the pieces are and which of them have to be found out first. Don't repeat the tree.
