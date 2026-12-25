---
name: send-review
description: Send the user your change for review, when they ask to see it.
---
The user gets the change as a pull request in their own window: the commits of the branch and what isn't committed yet, against the branch that it left. Nothing goes to GitHub.

In the checkout that you changed:

    cheaphand review --title "A short title, as for a pull request"

- `--base BRANCH` if it isn't to go into the main branch.
- A description only if the user asked for one: what changes and why, in a few lines of Markdown. Add `--body - <<'EOF'`, with the text and `EOF` on the lines after it.
- After more work, `cheaphand review` brings the same review up to date. It keeps its title and description unless you give others.

Then say in one line that it is there. Don't repeat the change. The user's comments on lines come to you as a message.
