//! What an agent hears of its item.

use cheaphand_protocol::{Progress, TODO_FORMAT, TodoItem, TodoTree};

/// What an agent hears that goes on after a break.
pub(super) const GO_ON: &str = "Go on with your item.";

/// What it hears with that message, about how its work goes.
pub(super) const HOW: &str = "How this goes:
- This folder is yours for it, and nothing is in it at first. If you need a repository, clone it here, or work in the one that my words name.
- Keep your steps with the tool todo, so that I can see where you are, and attach what belongs to the item, such as a pull request or a ticket.
- Do what is asked and no more. What you come across that can wait goes to the list with follow_up, and you leave it alone.
- If something isn't clear, is mine to decide or is much more than it sounds like, ask me with the tool ask before you go on.
- When it is done as asked and you have checked it, say so with done, and end your turn.";

/// The words of an item, with what is attached.
fn words(i: &TodoItem) -> String {
    let mut out = i.title.clone();
    if !i.done_when.is_empty() {
        out.push_str(&format!("\nDone when: {}", i.done_when));
    }
    if !i.notes.is_empty() {
        out.push_str(&format!("\nNotes: {}", i.notes));
    }
    for l in &i.links {
        out.push_str(&format!("\nAttached: {}", l.target));
    }
    out
}

/// What the items over it say, the outermost first.
fn above(t: &TodoTree, id: u64) -> Option<String> {
    let mut all: Vec<_> = t.above(id).map(words).collect();
    all.reverse();
    let one = |(n, w): (usize, &String)| format!("{}. {}", n + 1, w.replace('\n', "\n   "));
    let list: Vec<_> = all.iter().enumerate().map(one).collect();
    (!list.is_empty()).then(|| {
        let what = "It is a part of this, from the outside in. That is there so that you know what it is for, not for you to do:";
        format!("{what}\n{}", list.join("\n"))
    })
}

/// What was done beside it before, which it may build on.
fn before(t: &TodoTree, id: u64) -> Option<String> {
    let parent = t.get(id)?.parent;
    let done = t.children(parent).filter(|i| i.progress == Progress::Done);
    let line = |i: &TodoItem| {
        let mut l = format!("- {}", i.title);
        if !i.why.is_empty() {
            l.push_str(&format!(": {}", i.why.replace('\n', " ")));
        }
        if !i.folder.is_empty() {
            l.push_str(&format!(" (in {})", i.folder));
        }
        for a in &i.links {
            l.push_str(&format!(" {}", a.target));
        }
        l
    };
    let all: Vec<_> = done
        .filter(|i| parent != 0 || i.id == t.get(id).map_or(0, |i| i.from))
        .map(line)
        .collect();
    (!all.is_empty()).then(|| format!("Done already, beside it:\n{}", all.join("\n")))
}

/// The first message to the agent that works on an item.
pub(super) fn brief(t: &TodoTree, id: u64) -> String {
    let Some(i) = t.get(id) else {
        return String::new();
    };
    let head = format!("Work on this item of my todo list:\n\n{}", words(i));
    let mut all = vec![head];
    all.extend(above(t, id));
    all.extend(before(t, id));
    all.join("\n\n")
}

/// What the agent hears with the first message in the chat of an item that isn't begun.
pub(super) fn chat(t: &TodoTree, id: u64) -> String {
    let Some(i) = t.get(id) else {
        return String::new();
    };
    let mut all = vec![format!(
        "This is the chat of an item in the user's todo list. No work on it is begun: the user talks with you about it, and says when it is. Look at whatever helps, and change nothing unless they ask for it.\n\n{}",
        words(i)
    )];
    all.extend(above(t, id));
    let within: Vec<_> = t.children(id).map(|c| format!("- {}", c.title)).collect();
    if !within.is_empty() {
        all.push(format!("In it already:\n{}", within.join("\n")));
    }
    all.push(format!("Work out with them what it is about: ask about what isn't clear, one or two questions at a time. You can't change their list. Once they want it broken up into items, end your answer with those in such a block, from which they pick what they add:\n\n{TODO_FORMAT}"));
    all.join("\n\n")
}

/// What the user says to have a chat write down what came of it.
pub(super) fn propose() -> String {
    format!(
        "Write down what we worked out here as items for my todo list. Each is a piece of work that an agent can do by itself, with how to see that it is done. Leave out what isn't settled, and ask me about it instead. Put them at the end of your answer in such a block, from which I pick what I add:\n\n{TODO_FORMAT}"
    )
}

/// What an agent hears when the words change that it goes by.
pub(super) fn news(was: &TodoTree, is: &TodoTree, id: u64) -> Option<String> {
    let own = |t: &TodoTree| t.get(id).map(words);
    let mut out = Vec::new();
    if let Some(now) = own(is).filter(|w| Some(w) != own(was).as_ref()) {
        out.push(format!("The user changed your item. It says now:\n\n{now}"));
    }
    if let Some(now) = above(is, id).filter(|w| Some(w) != above(was, id).as_ref()) {
        out.push(format!("What your item is in was changed. {now}"));
    }
    (!out.is_empty()).then(|| out.join("\n\n"))
}
