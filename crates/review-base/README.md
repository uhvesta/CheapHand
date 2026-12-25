# The review of review-base

These are the components that review-base draws its window with: `crates/rb-app` of [knowledge-base](https://github.com/uhvesta/knowledge-base) at commit `d25db13`, under the Apache License 2.0 (`LICENSE`), without the made-up data that it is tried with. The desktop app imports them and shows them as the page of a review. `knowledge-base-app` and `review-query` come from that repository as they are.

The files are here, and not fetched from there, because they are changed so that they fit into the window of another app. `State::piece` says that they are in one. Without it they work and look as they do in review-base, but for a few lines named last.

In a piece:

- The whole review is there: the GitHub view with its conversation, commits and changed files, the editor, and the way between them. rb web's own bars, its lists of reviews and its terminal aren't. `Workbench::piece` opens it and takes the view to begin with.
- **Give** hands the comments that wait to the app (`Write::Give`), in place of a prompt to copy, and **Finish your review** asks it to post them (`Write::Finish`). A comment on the whole change is `Write::Remark`, and comes back as a comment without a path.
- What has nothing behind it isn't shown: reactions, tags, sessions, links, a number, branches, or a title's own number twice.
- In a narrow window the bars have pictures in place of words, the side column goes under the conversation, and the code comes before the files.
- The skin (`skin.rs`) has a color for what stands on a filled button, for tabs, bubbles and pairs of buttons. Code is colored on another thread, which now has the skin too, and a new skin colors again what is drawn already.

Everywhere: a badge says Draft or Merged where a review is that, a name has the same color however it is written, and the hint under a comment names Ctrl where there is no Command key.

To take these from knowledge-base again, the changes have to go there first. The commit that added this folder has it as it is there, so what differs since then (`git diff COMMIT -- crates/review-base`) is the patch. Then `review-base-app` in the workspace's `Cargo.toml` names the repository again, and this folder goes.
