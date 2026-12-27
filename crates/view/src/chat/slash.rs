//! What a list's lines and the slash commands do.

use cheaphand_protocol::{AgentMode, Command, IntentTo, Kept, Permissions, Quota, Verdict};
use cheaphand_text::{first_line, image_word, match_files};

use super::ask::Says;
use super::beside::OF_A_SESSION;
use super::earlier::Whole;
use super::shell::shell_word;
use super::travel::Trip;
use super::{Ask, Chat, Effect, Leaving, Shows};
use crate::commands::{DOCTOR, INIT, builtins, known, others, review, setting_of};
use crate::entry::{Body, Call, CallState};
use crate::intent::{Wanted, side_wanted};
use crate::intents::Wish;
use crate::menu::{Item, MachineWish, Menu, Pick};
use crate::show::code_blocks;

/// How long the list of files is good for, in milliseconds.
const FILES: u64 = 10_000;

/// The permission mode that a word names, as here or as elsewhere.
fn mode_of(word: &str) -> Option<Permissions> {
    match word.to_lowercase().as_str() {
        "off" | "default" => Some(Permissions::Ask),
        "everything" | "yolo" | "on" => Some(Permissions::All),
        "accept-edits" => Some(Permissions::Edits),
        w => w.parse().ok(),
    }
}

/// How well a command or a skill goes with what is typed, 0 being the same.
fn rank(name: &str, about: &str, word: &str, lower: &str) -> Option<usize> {
    if name == word {
        Some(0)
    } else if name.starts_with(lower) {
        Some(1)
    } else if word.len() > 1 && name.contains(lower) {
        Some(2)
    } else if word.len() > 2 && about.to_lowercase().contains(lower) {
        Some(3)
    } else {
        None
    }
}

impl Chat {
    // ------------------------------------------------------------ completing what is typed

    /// Offers what goes with what is being typed: files for an `@word`, commands for a `/word`. A
    /// list for other words than before begins at its best again.
    pub(super) fn offer(&mut self, anew: bool) {
        if self.menu.as_ref().is_some_and(|m| !m.typed) {
            return;
        }
        let at = self.menu.take().map_or(0, |m| m.at);
        let at = if anew { 0 } else { at };
        let files = self.word_after('@').map(|w| w.1.to_owned());
        let skills = self.within().map(|w| w.1.to_owned());
        let items = match (files, skills) {
            (Some(word), _) => self.files_for(&word),
            (_, Some(word)) => self.skills_for(&word),
            _ => self.commands_for(),
        };
        if !items.is_empty() {
            self.menu = Some(Menu::completing(items, at));
        } else if self.names_none() {
            let text = format!("No command matches \"{}\"", self.draft);
            self.menu = Some(Menu::completing(items, 0).about(vec![text]));
        }
    }

    /// Whether a command is typed that there isn't. A path is no command.
    fn names_none(&self) -> bool {
        let word = self.draft.strip_prefix('/');
        word.is_some_and(|w| {
            !w.contains(|c: char| c == '/' || c.is_whitespace())
                && known(w).is_none()
                && setting_of(w).is_none()
        })
    }

    /// The word that the caret is at the end of, if it begins with `sign`: where it begins, and
    /// what follows the sign.
    fn word_after(&self, sign: char) -> Option<(usize, &str)> {
        let (before, after) = self.draft.split_at_checked(self.caret)?;
        if after.starts_with(|c: char| !c.is_whitespace()) {
            return None;
        }
        let from = before.rfind(char::is_whitespace).map_or(0, |i| {
            i + before[i..].chars().next().map_or(1, char::len_utf8)
        });
        let from = from.max(self.shell().map_or(0, |s| s.begins));
        let word = before.get(from..)?.strip_prefix(sign)?;
        (!word.contains('"')).then_some((from, word))
    }

    /// The `/word` that the caret is at the end of, further on in a message. A skill can be named
    /// there, while a command does something only at the beginning.
    fn within(&self) -> Option<(usize, &str)> {
        let word = self.word_after('/').filter(|(from, _)| *from > 0);
        // In a command it is a path.
        word.filter(|_| self.shell().is_none())
    }

    /// Asks for what the folder has, since skills come and go while a session is open.
    fn look_at_folder(&mut self) {
        if self.folder_since.is_none_or(|t| self.now > t + FILES) && !self.cwd.is_empty() {
            self.folder_since = Some(self.now);
            let cwd = self.cwd.clone();
            self.ask(Ask::Folder { cwd, says: None });
        }
    }

    /// The skills that a `/word` within a message can name.
    fn skills_for(&mut self, word: &str) -> Vec<Item> {
        self.look_at_folder();
        let lower = word.to_lowercase();
        let all = self.folder.skills.iter();
        // Only /intent itself starts that one.
        let all = all.filter(|s| s.name != "intent");
        let mut found: Vec<_> = all
            .filter_map(|s| Some((rank(&s.name, &s.description, word, &lower)?, s)))
            .collect();
        // One that is written out is no longer a question.
        if found.iter().any(|(rank, _)| *rank == 0) {
            return Vec::new();
        }
        found.sort_by_key(|f| f.0);
        let item = |s: &Kept| {
            let pick = Pick::Skilled(s.name.clone());
            Item::new(
                format!("/{}", s.name),
                first_line(&s.description, 100),
                pick,
            )
        };
        found.into_iter().map(|(_, s)| item(s)).collect()
    }

    /// The chat beside this one that a line asks for.
    pub(super) fn wants_side(&self, line: &str) -> Option<Wanted> {
        side_wanted(line, |name| self.is_kind(name))
    }

    fn files_for(&mut self, word: &str) -> Vec<Item> {
        if self.files_since.is_none_or(|t| self.now > t + FILES) {
            self.files_since = Some(self.now);
            let cwd = self.cwd.clone();
            self.ask(Ask::Files { cwd });
        }
        let found = match_files(&self.files, word, 50);
        // One that is written out is no longer a question.
        if found.contains(&word) {
            return Vec::new();
        }
        let files = found
            .into_iter()
            .map(|f| Item::new(f, "", Pick::File(f.to_owned())));
        // At the very beginning it may be somebody to talk to.
        let kinds = if word.is_empty() || self.is_beside() || !self.draft.starts_with('@') {
            Vec::new()
        } else {
            self.kinds_like(word)
        };
        let kinds = kinds.into_iter();
        let kinds = kinds.map(|(n, about)| Item::new(n.clone(), &about, Pick::File(n)));
        kinds.chain(files).collect()
    }

    fn commands_for(&mut self) -> Vec<Item> {
        let Some(word) = self.draft.strip_prefix('/') else {
            return Vec::new();
        };
        if let Some((name, words)) = word.split_once(' ') {
            return self.words_for(name, words);
        }
        if word.contains(char::is_whitespace) {
            return Vec::new();
        }
        self.look_at_folder();
        let word = self.draft.strip_prefix('/').unwrap_or_default();
        let item = |name: &str, about: &str| {
            Item::new(
                format!("/{name}"),
                first_line(about, 100),
                Pick::Command(name.to_owned()),
            )
        };
        let own = builtins().iter();
        let own = own.filter(|b| self.is_here(b.name));
        let own = own.filter_map(|b| Some((self.name_command(b), self.about_command(b)?, b.name)));
        let kept = self.folder.commands.iter().chain(&self.folder.skills);
        // The command starts this one, or opens the chat that it is for.
        let kept = kept.filter(|k| k.name != "intent");
        let kept = kept.map(|k| (k.name.as_str(), k.description.as_str(), k.name.as_str()));
        let mut all: Vec<_> = own.collect();
        // Before anything is written, what the user has added stands where it is seen, after the one
        // that Enter would take. A list of all commands is long.
        let at = if word.is_empty() {
            all.len().min(1)
        } else {
            all.len()
        };
        all.splice(at..at, kept);
        let lower = word.to_lowercase();
        let mut found = Vec::new();
        for (name, about, own) in all {
            // What it is called elsewhere stands for it below.
            if own != word && name != word && known(word) == Some(own) {
                continue;
            }
            // `/new` is called something else in a chat beside.
            let rank = if own == word {
                Some(0)
            } else {
                rank(name, about, word, &lower)
            };
            if let Some(rank) = rank {
                found.push((rank, item(name, about)));
            }
        }
        // What it is called elsewhere is offered to who types that, once it is plain.
        let first = found.iter().any(|f| f.0 < 2);
        let plain = word.len() > 2 || word.len() == 2 && !first;
        for (name, to) in others(word).filter(|a| plain && !self.keeps(a.0)) {
            let Some(b) = builtins().iter().find(|b| b.name == to) else {
                continue;
            };
            let here = self.name_command(b);
            if let Some(about) = self.about_command(b).filter(|_| here != name) {
                let rank = usize::from(name != word);
                found.push((rank, item(name, &format!("/{here}: {about}"))));
            }
        }
        found.sort_by_key(|f| f.0);
        found.into_iter().map(|f| f.1).collect()
    }

    /// What can stand behind a command, where that is one of a few words.
    fn words_for(&self, name: &str, words: &str) -> Vec<Item> {
        if words.contains(char::is_whitespace) {
            return Vec::new();
        }
        let about = |s: &str| (s.to_owned(), String::new());
        let all: Vec<(String, String)> = match known(name) {
            Some("permissions" | "allow") => Permissions::ALL
                .map(|p| (p.name().to_owned(), format!("{} {}", p.label(), p.about())))
                .to_vec(),
            Some("mode") => AgentMode::ALL.map(|m| about(m.name())).to_vec(),
            Some("session") => vec![(
                "checkpoints".to_owned(),
                "the summary of each /compact".to_owned(),
            )],
            // Without a letter Enter shows the models.
            Some("model") if !words.is_empty() => vec![(
                "refresh".to_owned(),
                "ask Copilot which there are now, and pick one".to_owned(),
            )],
            Some("effort") => self.efforts().iter().map(|e| about(e)).collect(),
            _ => return Vec::new(),
        };
        let all = all.into_iter().filter(|a| a.0.starts_with(words));
        all.map(|(word, about)| {
            let line = format!("{name} {word}");
            Item::new(word, about, Pick::Line(line))
        })
        .collect()
    }

    /// What the command that was just written out takes, for behind the caret.
    pub fn takes(&self) -> &'static str {
        let name = self
            .draft
            .strip_prefix('/')
            .and_then(|d| d.strip_suffix(' '));
        let own = name.and_then(known);
        let b = own.and_then(|n| builtins().iter().find(|b| b.name == n));
        let b = b.filter(|b| self.about_command(b).is_some());
        b.map_or("", |b| b.takes)
    }

    /// Writes out the chosen line of a list that completes what is typed.
    pub fn complete(&mut self) {
        let chosen = self.menu.as_ref().filter(|m| m.typed);
        let Some(pick) = chosen.and_then(|m| m.chosen()).map(|i| i.pick.clone()) else {
            return;
        };
        match pick {
            Pick::Command(name) => {
                self.menu = None;
                self.write(&format!("/{name} "));
            }
            Pick::Line(line) => {
                self.menu = None;
                self.write(&format!("/{line}"));
            }
            pick => self.pick(pick),
        }
    }

    // ------------------------------------------------------------ picking

    /// Does what the chosen line of the list means.
    pub fn choose(&mut self) {
        let trail = self.trail();
        self.choose_it();
        self.came_by(trail);
    }

    fn choose_it(&mut self) {
        let Some(m) = &self.menu else { return };
        if !m.writes.is_empty() {
            let (key, value) = (m.writes.clone(), m.sought.clone().unwrap_or_default());
            self.menu = None;
            return self.change_setting(&key, value.trim());
        }
        let Some(i) = m.chosen().cloned() else {
            // Nothing goes with what is typed, which is for the message box then.
            if m.typed {
                self.menu = None;
                self.submit(false);
            }
            return;
        };
        if let Pick::Command(name) = &i.pick
            && m.typed
            && m.at == 0
            && let Some(word) = self.draft.strip_prefix('/').map(str::to_lowercase)
        {
            let same = *name == word || known(name).is_some_and(|n| known(&word) == Some(n));
            if !same && known(&word).is_some() {
                // It isn't offered now, and says why.
                self.menu = None;
                return self.submit(false);
            }
            if !same && !i.label[1..].starts_with(&word) {
                // Only what it does has the word in it. It is written out, for another Enter.
                return self.complete();
            }
        }
        self.chosen_with(&i);
        match i.pick {
            Pick::Model(id) => {
                self.menu = None;
                self.pick_model(id, i.size > 0);
            }
            // The list stays for another one.
            Pick::Cant(why) => self.flash(why),
            pick => self.pick(pick),
        }
    }

    pub fn pick(&mut self, pick: Pick) {
        self.menu = None;
        match pick {
            Pick::Command(name) if self.wants_words(&name) => {
                self.write(&format!("/{name} "));
                self.offer(true);
            }
            Pick::Command(line) | Pick::Line(line) => {
                self.write(&format!("/{line}"));
                self.submit(false);
            }
            Pick::File(path) if self.shell().is_some() => {
                self.put_word('@', &shell_word(&path));
            }
            Pick::File(path) => self.put_word('@', &image_word(&path)),
            Pick::Skilled(name) => self.put_word('/', &format!("/{name}")),
            Pick::Say(text) => self.write(&text),
            Pick::Model(id) => self.pick_model(id, false),
            Pick::Effort(e) => self.pick_effort(e),
            Pick::Models => self.ask_models(),
            Pick::Session { id, cwd, host } if !host.is_empty() => {
                self.effects.push(Effect::Elsewhere {
                    host,
                    session: id,
                    cwd,
                });
            }
            Pick::Session { id, .. } | Pick::Chat(id) => self.open(&id),
            Pick::Machine(w) => self.effects.push(Effect::Machine(w)),
            Pick::Carry(p) => self.pick_carry(p),
            Pick::Pull(url) => self.effects.push(Effect::Pull(url)),
            Pick::Review(id) => self.effects.push(Effect::Review(id)),
            Pick::ReviewIn(session, a) => self.go_to_review(&session, *a),
            Pick::AllSessions => self.ask_sessions(),
            Pick::Cant(why) => self.error(why),
            Pick::Copy(text) => self.copy(text, "the code block"),
            Pick::Setting(key) => self.pick_setting(&key),
            Pick::Write(key) => self.write_setting(&key),
            Pick::Value { key, value } => self.change_setting(&key, &value),
            Pick::Point { id, text } => self.look_back(&id, &text),
            Pick::Fork(at) => self.fork(at),
            Pick::Part { from, to } => self.pick_part(from, to),
            Pick::Rewind { talk, files, mine } => self.go_back(talk, files, mine),
            Pick::Mode(mode) => self.set_mode(mode),
            Pick::Permissions(mode) => self.send(Command::Permissions { mode }),
            Pick::Rules => self.offer_rules(),
            Pick::Rule(r) => self.offer_rule(r),
            Pick::Forget(r) => {
                self.tell(Command::Rule {
                    verdict: r.verdict,
                    rule: r.rule,
                    keep: r.keep,
                    remove: true,
                });
                self.show_when_told(Shows::Rules, Command::Rules);
            }
            Pick::Go(mode, permissions) => {
                if permissions != self.permissions {
                    self.tell(Command::Permissions { mode: permissions });
                }
                self.set_mode(mode);
                self.tell(Command::Prompt {
                    text: "Carry out the plan.".to_owned(),
                    queue: false,
                });
            }
            Pick::Server(name) => self.offer_server(&name),
            Pick::ServerLogin(name) => self.tell(Command::McpLogin { name }),
            Pick::ServerSwitch(name, on) => {
                self.switch_server(&name, on);
            }
            Pick::ServerTools(name) => self.tell_tools(&name),
            Pick::Agent(call) => self.effects.push(Effect::Agent { call, listed: true }),
            Pick::Running(call) => self.go_to_call(&call),
            Pick::Task { id, call } => self.open_task(&id, &call),
            Pick::Schedule(s) => {
                let items = vec![
                    Item::new("Take it away", "", Pick::Unschedule(s.id)),
                    Item::new("Leave it", "", Pick::Nothing),
                ];
                self.menu = Some(Menu::new(first_line(&s.text, 80), items));
            }
            Pick::Unschedule(id) => self.tell(Command::Unschedule { id }),
            Pick::Unqueue(which) => self.take_away(which),
            Pick::Plugin(name) => self.offer_plugin(&name),
            Pick::Skill(name) => self.offer_skill(&name),
            Pick::Reload => self.reload(),
            Pick::Kind(k) => self.pick_kind(k),
            Pick::Act(ask) => self.act_on(*ask),
            Pick::Nothing => {}
        }
    }

    /// Writes `word` out in place of the one that the caret is at, which begins with `sign`.
    fn put_word(&mut self, sign: char, word: &str) {
        let Some((from, _)) = self.word_after(sign) else {
            return;
        };
        // The rest of the message stays behind it, and the caret before it.
        let spaces = self.draft[self.caret..].bytes().take_while(|b| *b == b' ');
        let at = from..self.caret + spaces.count();
        let text = format!("{word} ");
        self.draft.replace_range(at.clone(), &text);
        self.caret = from + text.len();
        self.effects.push(Effect::Put { at, text });
    }

    // ------------------------------------------------------------ slash commands

    /// Does a slash command that wasn't typed, and leaves the message box as it is. `line` goes
    /// without its slash.
    pub fn command(&mut self, line: &str) {
        self.menu = None;
        if !self.slash(line) {
            self.error(format!("There is no command /{line}."));
        }
    }

    /// Does a slash command. `false` means that `line` is none, such as a path that starts a
    /// message.
    pub(super) fn slash(&mut self, line: &str) -> bool {
        let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        if matches!(name, "reload-plugins" | "reload-skills") {
            self.reload();
            return true;
        }
        // What the user keeps under a name comes before what others call something.
        let kept = self.keeps(name);
        let Some(command) = self.command_named(name) else {
            if let Some(key) = setting_of(name).filter(|_| !kept) {
                self.name_setting(format!("{key} {rest}").trim_end());
                return true;
            }
            return self.kept(name, rest);
        };
        let mut command = command;
        if command == "session" {
            match rest.split_once(char::is_whitespace).unwrap_or((rest, "")) {
                ("checkpoints" | "checkpoint" | "", which) => {
                    self.name_checkpoint(which.trim());
                    return true;
                }
                _ => command = "resume",
            }
        }
        let refused = self.is_beside() && OF_A_SESSION.contains(&command);
        if !refused && self.comes_later(command, line) {
            return true;
        }
        if command == "new" {
            self.take_along();
        }
        if self.is_beside() {
            if self.does_beside(command, rest) {
                return true;
            }
            if OF_A_SESSION.contains(&command) {
                self.flash(format!(
                    "/{name} is for a session, and this is a chat beside one."
                ));
                return true;
            }
        }
        match command {
            "help" => self.help(),
            "model" => self.name_model(rest),
            "effort" => self.name_effort(rest),
            "mode" if rest.is_empty() => self.offer_modes(),
            "mode" => match rest.parse::<AgentMode>() {
                Ok(m) => self.set_mode(m),
                Err(e) => self.error(format!("Sorry, {e}.")),
            },
            "plan" => self.work(line, AgentMode::Plan, rest),
            "autopilot" => self.work(line, AgentMode::Autopilot, rest),
            "goal" => self.name_goal(line, rest),
            "retry" if self.busy && self.way.is_none() => self.flash("The model is at work."),
            "retry" if self.way.is_none() => {
                self.flash("Nothing went wrong. Say how to go on.");
            }
            "retry" => self.send(Command::Retry),
            "intent" if self.wants_side(&format!("/{line}")).is_none() => self.name_intent(rest),
            // It is found out in the session itself.
            "intent" if self.in_tree => self.write_intent(rest),
            "side" | "btw" | "intent" => {
                let w = self.wants_side(&format!("/{line}"));
                self.effects.extend(w.map(Effect::Beside));
            }
            "permissions" | "allow" if rest.is_empty() => {
                self.show_when_told(Shows::Permissions, Command::Rules);
            }
            "permissions" => match mode_of(rest) {
                Some(mode) => self.send(Command::Permissions { mode }),
                None => self.error(
                    "/permissions takes ask, edits, auto, all or never. Without any it lists them.",
                ),
            },
            "allow" => match mode_of(rest) {
                Some(mode) => self.send(Command::Permissions { mode }),
                None => self.name_rule(Verdict::Allow, rest),
            },
            "ask" => self.name_rule(Verdict::Ask, rest),
            "deny" => self.name_rule(Verdict::Deny, rest),
            "yolo" => {
                let mode = if matches!(rest, "off" | "stop") {
                    Permissions::Ask
                } else {
                    Permissions::All
                };
                if mode == self.permissions {
                    self.flash(format!("{} already.", mode.label()));
                } else {
                    self.send(Command::Permissions { mode });
                }
            }
            "settings" => self.name_setting(rest),
            "kinds" => self.name_kind(rest),
            "new" | "sub" => {
                if command == "sub" {
                    if !self.has_talk() {
                        self.flash(
                            "Say something here first, then there is something to put it under.",
                        );
                        return true;
                    }
                    self.under.clone_from(&self.session);
                    self.open("");
                } else {
                    self.open_new();
                }
                if !rest.is_empty() {
                    self.send(Command::Prompt {
                        text: rest.to_owned(),
                        queue: false,
                    });
                }
            }
            "cd" => self.go_to_folder(rest),
            "machine" => {
                let w = MachineWish::Show(rest.to_owned());
                self.effects.push(Effect::Machine(w));
            }
            "move" => self.wants_to_move(rest.trim()),
            "resume" => {
                rest.clone_into(&mut self.seeks);
                self.ask_sessions();
            }
            "rewind" => self.travel(Trip::Rewind),
            "undo" => self.travel(Trip::Undo),
            "fork" => self.travel(Trip::Fork),
            "diff" => self.show_diff(rest),
            "review" => self.asks_for(line, review(rest)),
            "reviews" => self.ask(Ask::Reviews),
            "go" => self.go_to(rest),
            "init" => self.asks_for(line, INIT.to_owned()),
            "compact" => self.compact(rest),
            "uncompact" => self.tell_open(Command::Uncompact { id: String::new() }),
            "context" => self.tell_open(Command::Context),
            "usage" => self.tell_usage(),
            "status" => self.tell_status(),
            "doctor" => self.send(Command::Shell {
                command: DOCTOR.to_owned(),
                share: false,
            }),
            "copy" => self.copy_named(rest),
            "find" => {
                self.find(rest);
            }
            "rename" if rest.is_empty() && self.title.is_empty() => {
                self.error("Give it a name: /rename NAME.");
            }
            // The name it has is there to change.
            "rename" if rest.is_empty() => self.write(&format!("/rename {}", self.title)),
            // From the tree it is for one that only opens now.
            "rename" => self.send(Command::Rename {
                title: rest.to_owned(),
            }),
            "export" if self.session.is_empty() => self.flash("The session isn't open yet."),
            "export" => self.ask(Ask::Export {
                session: self.session.clone(),
                path: rest.to_owned(),
            }),
            "pr" => self.name_pull(rest),
            "pair" => self.effects.push(Effect::Pair),
            "app" => self.go_to_app(rest),
            "intents" => self.effects.push(Effect::Intents(Wish::read(rest))),
            "inbox" => self.effects.push(Effect::Inbox),
            "links" => self.ask(Ask::Links),
            "archive" => self.archive(),
            "unread" => self.mark_unread(),
            "archived" => {
                rest.clone_into(&mut self.seeks);
                self.ask(Ask::Archived);
            }
            "delete" => self.delete(),
            "tasks" => self.offer_work(None),
            "every" => self.schedule(rest, false),
            "after" => self.schedule(rest, true),
            "schedules" => self.offer_schedules(),
            "queue" => self.offer_queue(),
            "add-dir" if rest.is_empty() => self.error("Name a folder: /add-dir FOLDER."),
            "add-dir" => self.tell_open(Command::AddDir {
                path: rest.to_owned(),
            }),
            "skills" => self.manage(true, rest),
            "agents" if rest.is_empty() => self.ask_folder(Says::Agents),
            "agents" if !self.folder.agents.iter().any(|a| a.name == rest) => self.error(format!(
                "There is no agent {rest} here. /agents lists them."
            )),
            "agents" => {
                let mut o = self.opening.clone();
                rest.clone_into(&mut o.agent);
                self.first = Some(o);
                self.open("");
            }
            "profile" if rest.is_empty() => self.ask_folder(Says::Profiles),
            "profile" if !self.folder.profiles.iter().any(|p| p.name == rest) => self.error(
                format!("There is no profile {rest} here. /profile lists them."),
            ),
            "profile" => {
                let mut o = self.opening.clone();
                rest.clone_into(&mut o.profile);
                self.first = Some(o);
                self.open("");
            }
            "plugins" => self.manage(false, rest),
            "mcp" => self.name_server(rest),
            "trust" if self.busy => self.note("The model is working; stop it first."),
            "trust" if self.folder.trusted => self.note("This folder is trusted already."),
            "trust" => {
                let cwd = self.cwd.clone();
                self.ask(Ask::Trust { cwd });
            }
            "login" => self.send(Command::Login),
            "detach" => self.leave(Leaving::Detach),
            "quit" => self.leave(Leaving::Close),
            _ => return false,
        }
        true
    }

    /// Whether a command does nothing without words behind it.
    fn wants_words(&self, name: &str) -> bool {
        let b = builtins().iter().find(|b| b.name == name);
        b.is_some_and(|b| !b.takes.is_empty() && !b.takes.starts_with('['))
            && self.draft != format!("/{name} ")
    }

    /// The command of cheaphand's own that goes by this name here.
    pub(super) fn command_named(&self, name: &str) -> Option<&'static str> {
        known(name).filter(|n| *n == name || !self.keeps(name))
    }

    fn keeps(&self, name: &str) -> bool {
        let mut all = self.folder.commands.iter().chain(&self.folder.skills);
        all.any(|k| k.name == name)
    }

    /// Starts a new session in `folder`, named from the one there is.
    fn go_to_folder(&mut self, folder: &str) {
        if folder.is_empty() {
            let place = self.told_place();
            return self.note(format!("This session works in {place}."));
        }
        let to = match folder.strip_prefix('~') {
            Some(rest) => format!("{}{rest}", self.home),
            None if folder.starts_with('/') => folder.to_owned(),
            None => format!("{}/{folder}", self.cwd),
        };
        let mut parts: Vec<&str> = Vec::new();
        for p in to.split('/') {
            match p {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                p => parts.push(p),
            }
        }
        self.cwd = format!("/{}", parts.join("/"));
        self.files_since = None;
        self.open("");
    }

    /// Its folder for who asks, also one that was made for it.
    fn told_place(&self) -> String {
        match (self.own_folder(), self.host.as_str()) {
            (None, _) => self.place(),
            (Some(f), "") => format!("{f}, a new folder of its own"),
            (Some(f), host) => format!("{host}:{f}, a new folder of its own"),
        }
    }

    fn tell_status(&mut self) {
        let mut rows = vec![("Version", cheaphand_protocol::VERSION.to_owned())];
        let session = if self.title.is_empty() {
            self.session.clone()
        } else {
            format!("{}, {}", self.title, self.session)
        };
        rows.push(("Session", session));
        rows.push(("Folder", self.told_place()));
        rows.push(("Model", format!("{} {}", self.model, self.effort)));
        rows.push(("Works as", self.mode.name().to_owned()));
        rows.push((
            "Permissions",
            format!("{} ({})", self.permissions.label(), self.permissions.name()),
        ));
        let u = self.usage;
        rows.push(("Context", super::in_use(u.context, u.limit, u.compact_at)));
        if !self.servers.is_empty() {
            let names: Vec<_> = self.servers.iter().map(|s| s.name.as_str()).collect();
            rows.push(("MCP servers", names.join(", ")));
        }
        let path = cheaphand_text::tilde(&self.settings.path, &self.home);
        rows.push(("Settings", path));
        let mut text = "This session:".to_owned();
        for (name, value) in rows {
            text.push_str(&format!("\n  {name}: {}", value.trim()));
        }
        self.note(text);
    }

    /// What is in the folder is looked up anew each time it is told.
    fn ask_folder(&mut self, says: Says) {
        let cwd = self.cwd.clone();
        self.ask(Ask::Folder {
            cwd,
            says: Some(says),
        });
    }

    /// Runs a kept message or a skill.
    fn kept(&mut self, name: &str, rest: &str) -> bool {
        // Elsewhere what a plugin brings goes by `/PLUGIN:NAME`.
        let own = name.split_once(':').map_or(name, |(_, own)| own);
        let name = if self.keeps(name) { name } else { own };
        let line = format!("{name} {rest}");
        // The server has the text of cheaphand's own skills, which have no file.
        let own = |s: &Kept| s.name == name && s.path.is_empty();
        if self.folder.commands.iter().any(|c| c.name == name) || self.folder.skills.iter().any(own)
        {
            let run = Command::Run {
                name: name.to_owned(),
                args: rest.to_owned(),
            };
            self.in_turn(line.trim_end(), vec![run]);
            return true;
        }
        if self.folder.skills.iter().any(|s| s.name == name) {
            // The server tells the model where it is, as for one that is named further on.
            let line = line.trim_end();
            self.asks_for(line, format!("/{line}"));
            return true;
        }
        if name.is_empty() || name.contains('/') {
            return false;
        }
        self.error(format!("There is no command /{name}. /help lists them."));
        true
    }

    /// Gives a command that only makes sense in an open session.
    pub(super) fn tell_open(&mut self, c: Command) {
        if self.ready {
            self.tell(c);
        } else {
            self.flash("The session isn't open yet.");
        }
    }

    /// Switches to `mode`, and begins with `task` if there is one.
    fn work(&mut self, line: &str, mode: AgentMode, task: &str) {
        if task.is_empty() {
            return self.set_mode(if mode == self.mode {
                AgentMode::Chat
            } else {
                mode
            });
        }
        let task = Command::Prompt {
            text: task.to_owned(),
            queue: false,
        };
        self.in_turn(line, vec![Command::Mode { mode }, task]);
    }

    /// Has the model do what a command stands for.
    fn asks_for(&mut self, line: &str, text: String) {
        self.in_turn(line, vec![Command::Prompt { text, queue: false }]);
    }

    fn name_goal(&mut self, line: &str, rest: &str) {
        match (rest, &self.goal) {
            ("", None) => self.note("No goal is set. /goal GOAL sets one: the model works until a check after each turn finds it met."),
            ("", Some(g)) => {
                let text = format!("The goal: {}\n{} so far. {} /goal off gives it up.", g.text, cheaphand_text::plural(g.turns as usize, "turn"), g.why);
                self.note(text);
            }
            ("off" | "clear" | "stop", _) => self.tell_open(Command::Goal { text: String::new() }),
            ("resume" | "continue", _) => self.tell_open(Command::Resume),
            ("intent", _) if self.intent.latest().is_empty() => {
                self.error("There is no intent to make a goal of. /intent works one out.");
            }
            ("intent", _) => {
                let text = self.intent.latest().to_owned();
                self.after_commands(line, Command::Goal { text });
            }
            _ => self.after_commands(line, Command::Goal { text: rest.to_owned() }),
        }
    }

    /// `/intent` with what is to be done with it.
    pub(super) fn name_intent(&mut self, rest: &str) {
        let (word, text) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let to = match word {
            "pin" => IntentTo::Pin,
            "unpin" => IntentTo::Unpin,
            "clear" => IntentTo::Clear,
            "undo" | "back" => IntentTo::Back,
            _ => return,
        };
        let text = text.trim().to_owned();
        let c = Command::Intent { to, text };
        if self.is_beside() {
            // It is the session's, which this chat works it out for.
            let session = self.opening.beside.clone();
            return self.ask(Ask::Command {
                session,
                command: c,
            });
        }
        if to == IntentTo::Pin {
            self.send(c);
        } else {
            self.tell_open(c);
        }
    }

    fn tell_usage(&mut self) {
        self.tell_open(Command::Usage);
        if self.ready {
            self.tell(Command::Quota);
        }
    }

    pub(super) fn tell_quota(&mut self, list: &[Quota]) {
        for q in list {
            let resets = if q.resets.is_empty() {
                String::new()
            } else {
                format!(", until {}", q.resets)
            };
            self.note(if q.limit == 0 {
                format!("Your account: {} used {}, with no limit.", q.name, q.used)
            } else {
                format!(
                    "Your account: {} of {} {} used, {}% left{resets}.",
                    q.used, q.limit, q.name, q.left
                )
            });
        }
    }

    /// `/copy`, `/copy code`, `/copy output` and `/copy command`.
    pub fn copy_named(&mut self, what: &str) {
        let further = what == "code" || what.parse::<usize>().is_ok_and(|n| n > 1);
        if further && self.is_part() {
            return self.once_whole(Whole::Copy(what.to_owned()));
        }
        let latest = self.entries.iter().rev();
        let found = match what {
            "code" => return self.copy_code(),
            n if n.is_empty() || n.parse::<usize>().is_ok_and(|n| n > 0) => {
                let n = n.parse().unwrap_or(1);
                let mut answers = latest.filter_map(|e| match &e.body {
                    Body::Answer(t) => Some(t.clone()),
                    _ => None,
                });
                let what = if n == 1 {
                    "the last answer"
                } else {
                    "an earlier answer"
                };
                answers.nth(n - 1).map(|t| (t, what))
            }
            "output" => {
                let ended = |c: &Call| matches!(c.state, CallState::Done | CallState::Failed);
                let mut all = latest
                    .filter_map(|e| e.call())
                    .map(|c| (ended(c), crate::clean(c.result().0).into_owned()));
                let last = all.find(|(ended, t)| *ended || !t.trim().is_empty());
                let text = last.map(|l| l.1);
                if text.as_ref().is_some_and(|t| t.trim().is_empty()) {
                    return self.flash("The last command printed nothing.");
                }
                text.map(|t| (t, "the last output"))
            }
            "id" => {
                let id = Some(self.session.clone()).filter(|s| !s.is_empty());
                id.map(|id| (id, "the session's ID"))
            }
            "command" => latest
                .filter_map(|e| e.call())
                .find(|c| c.is_shell())
                .map(|c| (c.args.clone(), "the last command")),
            _ => {
                return self
                    .error("/copy takes code, output, command or id, a number for an earlier answer, or nothing for the last one.");
            }
        };
        match found {
            Some((text, what)) => self.copy(text, what),
            None => self.flash("There is nothing to copy yet."),
        }
    }

    fn copy_code(&mut self) {
        let mut blocks: Vec<_> = self
            .entries
            .iter()
            .filter_map(|e| match &e.body {
                Body::Answer(t) => Some(code_blocks(t)),
                _ => None,
            })
            .flatten()
            .collect();
        match blocks.len() {
            0 => self.flash("No answer has a code block."),
            1 => self.copy(blocks.remove(0), "the code block"),
            _ => {
                // The latest is what is mostly meant.
                let items = blocks
                    .into_iter()
                    .rev()
                    .map(|b| {
                        let lines = b.lines().count();
                        let hint = cheaphand_text::plural(lines, "line");
                        Item::new(first_line(&b, 40), hint, Pick::Copy(b))
                    })
                    .collect();
                self.menu = Some(Menu::new("Copy which one?", items));
            }
        }
    }

    /// All keys and commands. It is a list, so that nothing of it stays in the conversation.
    fn help(&mut self) {
        let mut items = self.keys_help.clone();
        // In a chat beside a session some have no use, or do something else.
        items.extend(builtins().iter().filter_map(|b| {
            let (does, name) = (self.about_command(b)?, self.name_command(b));
            Some(Item {
                group: "Commands",
                plain: true,
                about: format!("/{name} {}", b.takes).trim_end().to_owned(),
                ..Item::new(format!("/{name}"), does, Pick::Command(b.name.to_owned()))
            })
        }));
        self.menu = Some(Menu::new("Keys and commands", items).searched());
    }
}
