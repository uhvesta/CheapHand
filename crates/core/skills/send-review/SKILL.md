---
name: send-review
description: Hand the user your change as a pull request on their own machine, whenever code is ready for their review.
---
It opens in review-base on the user's machine: the commits of the branch and what isn't committed yet, against the branch that it left. Nothing goes to GitHub, and you don't push or open anything there unless the user asks for that.

In the checkout that you changed:

    cheaphand review --title "TITLE" --body - <<'EOF'
    DESCRIPTION
    EOF

TITLE: what is true once this is merged, in under 70 characters

DESCRIPTION: these sections. What, Why, Approach and Tested are always there, the others only when there is something to say.

    **What:** What's different for whoever uses it. 1 or 2 sentences.

    **Why:** The problem it solves, or who asked for it. 1 or 2 sentences.

    **Approach:** How it works and which file to read first. Up to 4 bullets.

    **When it fails:** Each way it can realistically fail, as "cause: what happens, what's left behind". Crashes and data loss first. Up to 4 bullets.

    **Tradeoffs:** What was given up, and for what. Name the option not taken.

    **Gotchas:** What would catch someone out later, using or changing it.

    **Tested:** What ran and what it showed. Then what wasn't tested.

Describe the change for someone who hasn't seen the task.
Put each fact in one section only:
- It goes wrong while running: When it fails.
- You could have chosen otherwise: Tradeoffs.
- It catches someone changing or using it later: Gotchas.
- It only explains how the code works: Approach.
Read the error paths in the code before writing When it fails, and say only what they do.
If you didn't check one, say so. Leave the section out only if the change adds no new way to fail.
Leave out Tradeoffs or Gotchas if empty. Never write "None".
Don't list files or retell the diff.
If you don't know why, say so. Don't make up a reason.
Put changes that don't belong to this one under Approach, starting "Also:".
Stay under 150 words, or 200 with When it fails. If you can't, say whether to split it.

`--base BRANCH` if it isn't to go into the main branch. After more work, `cheaphand review` alone brings the same review up to date. Give a title and a description again once they no longer fit.

Then say in one line that it is there. Don't repeat the change. The user's comments on lines come to you as a message.
