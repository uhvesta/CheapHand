use cheaphand_protocol::{
    Checkpoint, Choice as Offer, Decision, Event, Field, FieldKind, FileChange, Keep, Kept,
    McpServer, Point, SettingKind, SettingView, Tally, Verdict,
};
use serde_json::{Value, json};

use super::*;

mod beside;
mod carry;
mod earlier;
mod line;
mod models;
mod pasted;
mod work;

const S: &str = "s1";

/// A chat with an open session, and what the server was asked for since.
struct T(Chat);

fn setting(key: &str, value: &str) -> SettingView {
    SettingView {
        key: key.into(),
        kind: SettingKind::Text,
        value: value.into(),
        default: String::new(),
        set: !value.is_empty(),
        choices: Vec::new(),
        about: format!("about {key}"),
    }
}

impl T {
    fn new() -> Self {
        let mut c = Chat::new("/home/me/shop", "/home/me", OpenSession::default());
        c.now = 10_000;
        c.open("");
        let mut t = Self(c);
        t.serve();
        t.on(Event::Ready {
            model: "m1".into(),
            effort: String::new(),
            cwd: "/home/me/shop".into(),
            resumed: false,
            mode: AgentMode::Chat,
            permissions: Permissions::Ask,
            lent: Vec::new(),
        });
        t.asks();
        t
    }

    fn on(&mut self, e: Event) {
        self.0.happened(S, e.into());
    }

    fn by(&mut self, agent: &str, event: Event) {
        let agent = Some(agent.to_owned());
        self.0.happened(S, Happened { agent, event });
    }

    /// The effects, with each answer a small server would give already given.
    fn serve(&mut self) -> Vec<Effect> {
        let all = self.0.effects();
        for e in &all {
            let Effect::Ask(a) = e else { continue };
            let v = match a {
                Ask::Open(_) => json!({"session": S}),
                Ask::Folder { .. } => json!({"trusted": true}),
                Ask::Settings { .. } | Ask::Set { .. } => serde_json::to_value(SettingsView {
                    path: "/c.json".into(),
                    settings: vec![
                        setting("model", ""),
                        setting("notify", "away"),
                        setting("notify_on", "done, question, error"),
                    ],
                })
                .unwrap(),
                Ask::Command { .. } => json!({}),
                _ => Value::Null,
            };
            if !v.is_null() {
                self.0.answered(a.clone(), Ok(v));
            }
        }
        all
    }

    /// The methods that the server was asked for, with their parameters.
    fn asks(&mut self) -> Vec<(String, Value)> {
        let asks = self.serve().into_iter().filter_map(|e| match e {
            Effect::Ask(a) => Some(a.request()),
            _ => None,
        });
        asks.collect()
    }

    fn say(&mut self, text: &str) -> Vec<(String, Value)> {
        self.0.typed(text, text.len());
        self.0.submit(false);
        self.asks()
    }

    fn last(&self) -> &Body {
        &self.0.entries.last().unwrap().body
    }

    fn noted(&self) -> &str {
        match self.last() {
            Body::Note(t) | Body::Error(t) => t,
            b => panic!("{b:?}"),
        }
    }

    fn labels(&self) -> Vec<String> {
        let m = self.0.menu.as_ref().expect("a list");
        m.shown().iter().map(|i| i.label.clone()).collect()
    }

    fn permission(&mut self, id: &str) {
        self.on(Event::ToolStart {
            id: "c1".into(),
            tool: "bash".into(),
            args: "make".into(),
        });
        self.on(Event::Permission {
            id: id.into(),
            call: "c1".into(),
            tool: "bash".into(),
            detail: "make".into(),
            why: String::new(),
            suggest: vec!["bash(make:*)".into(), "bash(cp:*)".into()],
            edits: false,
        });
    }
}

fn method(a: &[(String, Value)]) -> Vec<&str> {
    a.iter().map(|a| a.0.as_str()).collect()
}

#[test]
fn a_message_goes_to_the_session_and_its_answer_grows() {
    let mut t = T::new();
    let a = t.say("hello");
    assert_eq!(
        a,
        [(
            "session.prompt".to_owned(),
            json!({"text": "hello", "session": S})
        )]
    );
    t.on(Event::Busy);
    t.on(Event::User {
        text: "hello".into(),
    });
    for p in ["He", "llo."] {
        t.on(Event::Delta { text: p.into() });
    }
    assert!(t.0.entries.last().unwrap().live && t.0.busy);
    t.on(Event::Answer {
        text: "Hello.".into(),
    });
    t.on(Event::Idle { aborted: false });
    assert_eq!(*t.last(), Body::Answer("Hello.".into()));
    assert!(!t.0.entries.last().unwrap().live && !t.0.busy);
    assert_eq!(t.0.entries.len(), 3);
}

#[test]
fn what_is_typed_before_the_session_is_open_is_sent_once_it_is() {
    let mut c = Chat::new("/w", "/h", OpenSession::default());
    c.open("");
    c.typed("first", 5);
    c.submit(false);
    c.typed("/plan", 5);
    c.submit(false);
    let mut t = T(c);
    // Its events may be here before the answer that names it.
    t.on(Event::Ready {
        model: "m".into(),
        effort: String::new(),
        cwd: "/w".into(),
        resumed: false,
        mode: AgentMode::Chat,
        permissions: Permissions::Ask,
        lent: Vec::new(),
    });
    assert!(!t.0.ready);
    assert_eq!(
        method(&t.asks()),
        ["folder.info", "settings.get", "session.open"]
    );
    assert!(t.0.ready);
    assert_eq!(method(&t.asks()), ["session.prompt", "session.mode"]);
}

#[test]
fn what_cant_be_sent_comes_back_into_the_box() {
    let mut c = Chat::new("/w", "/h", OpenSession::default());
    c.open("");
    c.typed("do it", 5);
    c.submit(false);
    let open = c.effects().into_iter().find_map(|e| match e {
        Effect::Ask(a @ Ask::Open(_)) => Some(a),
        _ => None,
    });
    c.answered(open.unwrap(), Err("No runtime.".into()));
    assert_eq!(c.draft(), "do it");
    // The next message tries again.
    c.submit(false);
    let again = c.effects();
    assert!(again.iter().any(|e| matches!(e, Effect::Ask(Ask::Open(_)))));
}

/// Who goes on to another session before the first one is open is in that one, with all that it tells,
/// and what they say goes there.
#[test]
fn a_session_that_was_left_before_it_opened_changes_nothing() {
    let mut c = Chat::new("/w", "/h", OpenSession::default());
    let open = |c: &mut Chat, resume: &str| {
        c.open(resume);
        let asks = c.effects().into_iter();
        let mut asks = asks.filter_map(|e| match e {
            Effect::Ask(a @ Ask::Open(_)) => Some(a),
            _ => None,
        });
        asks.next().unwrap()
    };
    let left = open(&mut c, "");
    let here = open(&mut c, "s2");
    c.typed("for the second", 14);
    c.submit(false);
    c.answered(left, Ok(json!({"session": "s1"})));
    assert!(c.session.is_empty());
    let leaves = |e: &Effect| matches!(e, Effect::Ask(Ask::Leave(s)) if s == "s1");
    assert!(c.effects().iter().any(leaves));
    // Its past may come before the answer.
    let user = |text: &str| Happened::from(Event::User { text: text.into() });
    c.happened("s1", user("elsewhere"));
    c.happened("s2", user("what was said"));
    c.answered(here, Ok(json!({"session": "s2"})));
    let said: Vec<_> = { c.entries.iter() }
        .filter_map(|e| match &e.body {
            Body::User(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!((c.session.as_str(), said), ("s2", vec!["what was said"]));
}

#[test]
fn a_command_waits_for_a_yes() {
    let mut t = T::new();
    t.on(Event::Busy);
    t.permission("q1");
    let state = |t: &T| t.0.entries.last().unwrap().call().unwrap().state;
    assert_eq!(state(&t), CallState::Asking);
    // A key that was meant for the message doesn't answer it.
    assert!(!t.0.answer_key('1'));
    t.0.now += 1000;
    // No letter answers, and what holds for good is never what a digit gives by itself.
    assert!(!t.0.answer_key('p') && !t.0.answer_key('Y'));
    t.0.step_answer(false);
    assert!(t.0.turn_answer(false) && t.0.answer_key('2'));
    assert_eq!(state(&t), CallState::Running);
    let a = t.asks();
    assert_eq!(a[0].0, "session.answer");
    assert_eq!(a[0].1["decision"], "always");
    assert_eq!(a[0].1["rule"], "bash(make:*)\nbash(cp:*)");
    assert_eq!(a[0].1["keep"], "project");
    assert!(t.0.questions.is_empty());
}

#[test]
fn words_refuse_a_command_and_answer_a_question() {
    let mut t = T::new();
    t.permission("q1");
    t.0.now += 1000;
    // Whatever letter it begins with, a sentence approves nothing.
    let a = t.say("please use ninja");
    assert_eq!(a[0].1["decision"], json!(Decision::Deny));
    assert_eq!(a[0].1["feedback"], "please use ninja");
    let c = t.0.entries.last().unwrap().call().unwrap();
    assert_eq!(c.result().1, "not run: please use ninja");
    // The plain words for it are those answers, and nothing else is.
    for (word, decision) in [
        ("yes", "once"),
        ("Y", "once"),
        ("no", "deny"),
        ("a", "deny"),
    ] {
        t.permission(word);
        t.0.now += 1000;
        let a = t.say(word);
        assert_eq!(a[0].1["decision"], *decision, "{word}");
        assert_eq!(t.0.draft(), "");
    }
    // With words behind a yes it runs, and they go along.
    t.permission("q3");
    t.0.now += 1000;
    t.0.amend();
    assert!(t.0.amends());
    let a = t.say("then the tests");
    assert_eq!(method(&a), ["session.answer", "session.prompt"]);
    assert_eq!(a[0].1["decision"], "once");
    assert_eq!(a[1].1["text"], "then the tests");
    // Escape takes the words back, and then stops the turn.
    t.on(Event::Busy);
    t.permission("q4");
    t.0.now += 1000;
    t.0.typed("maybe", 5);
    assert_eq!(t.0.answer_at, 2);
    t.0.escape();
    assert!(!t.0.amends() && t.0.draft().is_empty() && t.asks().is_empty());
    t.0.escape();
    assert_eq!(method(&t.asks()), ["session.abort"]);
    t.0.answer_key('3');
    t.asks();
    let offers = ["red", "blue"].map(|l| Offer::new(l, ""));
    let ask = Event::question("q2", "Which?", offers);
    t.on(ask.clone());
    t.0.now += 1000;
    assert_eq!(t.say("2 greens")[0].1["text"], "2 greens");
    t.on(ask.clone());
    t.0.now += 1000;
    t.0.step_answer(false);
    assert!(t.0.answer(t.0.answer_at));
    assert_eq!(t.asks()[0].1["text"], "blue");
    t.on(ask);
    t.0.now += 1000;
    // The last line is for words, and digits are some there.
    assert!(t.0.answer_key('3') && t.0.amends() && t.asks().is_empty());
    assert!(!t.0.answer_key('1'));
}

fn field(key: &str, choices: &[&str]) -> Field {
    Field {
        key: key.into(),
        title: key.to_uppercase(),
        choices: choices.iter().map(|c| Offer::new(*c, "")).collect(),
        own: true,
        ..Field::default()
    }
}

impl T {
    fn form(&mut self, fields: impl IntoIterator<Item = Field>) {
        self.on(Event::Question {
            id: "f".into(),
            text: "About it".into(),
            choices: Vec::new(),
            fields: fields.into_iter().collect(),
            server: String::new(),
        });
        self.0.now += 1000;
    }

    fn at_page(&self) -> usize {
        self.0.form().unwrap().at
    }
}

#[test]
fn several_questions_are_answered_page_by_page() {
    let mut t = T::new();
    let three = || ["a", "b", "c"].map(|k| field(k, &["1", "2", "3"]));
    t.form(three());
    // A digit takes what it says, Enter the line that is chosen, and each goes on to the next.
    t.0.answer_key('2');
    assert_eq!(t.at_page(), 1);
    t.0.step_answer(false);
    t.0.step_answer(false);
    t.0.submit(false);
    assert_eq!(t.at_page(), 2);
    // What was picked is there when one goes back.
    assert!(t.0.turn_page(true) && t.0.turn_page(true));
    assert_eq!((t.at_page(), t.0.answer_at), (0, 1));
    assert!(t.0.answers()[1].ticked);
    let pages: Vec<_> = t.0.form().unwrap().pages().map(|p| p.1).collect();
    assert_eq!(pages, [true, true, false]);
    // What is written stays with its page.
    t.0.go_to_page(2);
    t.0.typed("sev", 3);
    t.0.turn_page(true);
    assert_eq!(t.0.draft(), "");
    t.0.turn_page(false);
    assert_eq!((t.0.draft(), t.0.answer_at), ("sev", 3));
    t.0.typed("seven", 5);
    t.0.submit(false);
    let sent = &t.asks()[0].1;
    assert_eq!(
        sent["filled"],
        json!({"a": ["2"], "b": ["3"], "c": ["seven"]})
    );
    assert!(t.0.questions.is_empty() && t.0.draft().is_empty());

    // One that was passed over is come back to, once.
    t.form(three());
    t.0.turn_page(false);
    t.0.answer_key('1');
    t.0.answer_key('1');
    assert_eq!(t.at_page(), 0);
    assert!(t.0.form().unwrap().wrong.starts_with("No answer here yet"));
    t.0.go_to_page(2);
    t.0.submit(false);
    assert_eq!(t.asks()[0].1["filled"], json!({"b": ["1"], "c": ["1"]}));
}

#[test]
fn a_question_is_declined_or_cancelled_and_that_is_not_the_same() {
    let mut t = T::new();
    t.on(Event::Busy);
    t.form([field("a", &["x"])]);
    assert!(t.0.decline());
    assert_eq!(t.asks()[0].1["how"], "decline");
    t.form([field("a", &["x"])]);
    t.0.typed("wo", 2);
    // Escape takes the words back first. The turn goes on after the second.
    t.0.escape();
    assert!(t.0.draft().is_empty() && t.asks().is_empty());
    t.0.escape();
    let asks = t.asks();
    assert_eq!(
        (method(&asks), &asks[0].1["how"]),
        (vec!["session.reply"], &json!("cancel"))
    );
    // One that only just came isn't what Escape was for.
    t.form([field("a", &["x"])]);
    t.0.questions.clear();
    t.on(Event::question("q", "Which?", [Offer::new("x", "")]));
    t.0.escape();
    assert_eq!(method(&t.asks()), ["session.abort"]);
}

#[test]
fn every_kind_of_field_takes_what_it_is_for() {
    let mut t = T::new();
    let many = Field {
        kind: FieldKind::Several,
        preset: vec!["x".into()],
        ..field("many", &["x", "y", "z"])
    };
    let count = Field {
        kind: FieldKind::Whole,
        least: Some(1.into()),
        most: Some(5.into()),
        must: true,
        own: false,
        ..field("count", &[])
    };
    let strict = Field {
        own: false,
        choices: vec![Offer {
            value: "true".into(),
            ..Offer::new("Yes", "")
        }],
        ..field("strict", &[])
    };
    t.form([many, count, strict]);
    // Ticks: the last can be taken away again, and own words go along.
    assert!(t.0.answers()[0].ticked);
    t.0.step_answer(false);
    assert!(t.0.tick_answer());
    t.0.answer_at = 0;
    assert!(t.0.tick_answer() && !t.0.form().unwrap().is_picked(0));
    t.0.typed("w", 1);
    assert_eq!(t.0.answer_at, 3);
    t.0.submit(false);
    // A number is written or counted, and one that doesn't fit stays.
    assert_eq!((t.at_page(), t.0.draft()), (1, ""));
    t.0.submit(false);
    assert_eq!(t.0.form().unwrap().wrong, "This one needs an answer.");
    t.0.typed("9", 1);
    t.0.submit(false);
    let wrong = &t.0.form().unwrap().wrong;
    assert_eq!(wrong, "This takes a whole number from 1 to 5.");
    t.0.step_answer(true);
    assert_eq!(t.0.draft(), "5");
    t.0.step_answer(false);
    t.0.submit(false);
    // Nothing else can be written where there is a choice alone.
    t.0.typed("n", 1);
    assert_eq!(t.0.draft(), "");
    assert_eq!(t.0.answers().len(), 1);
    t.0.submit(false);
    let want = json!({"many": ["y", "w"], "count": ["4"], "strict": ["true"]});
    assert_eq!(t.asks()[0].1["filled"], want);
}

#[test]
fn what_was_being_written_waits_for_the_question() {
    let mut t = T::new();
    t.on(Event::Busy);
    t.0.write("then look at the");
    t.permission("q1");
    assert_eq!(t.0.draft(), "");
    // Fingers don't stop at once.
    t.0.now += 100;
    t.0.typed(" l", 2);
    t.0.now += 500;
    t.0.typed("ogs", 3);
    assert!(!t.0.amends() && t.0.draft().is_empty());
    t.0.now += 1000;
    assert!(t.0.answer_key('1'));
    assert_eq!(t.0.draft(), "then look at the logs");
}

#[test]
fn a_key_that_is_held_answers_one_question() {
    let mut t = T::new();
    t.permission("q1");
    t.permission("q2");
    t.0.now += 1000;
    t.0.submit(false);
    assert_eq!(method(&t.asks()), ["session.answer"]);
    // The first repeat comes after a while, and then one after the other.
    t.0.now += 660;
    for _ in 0..60 {
        t.0.submit(false);
        assert!(!t.0.answer_key('1'));
        t.0.now += 33;
    }
    assert!(t.asks().is_empty() && t.0.questions.len() == 1);
    t.0.now += 200;
    t.0.submit(false);
    assert_eq!(method(&t.asks()), ["session.answer"]);
}

#[test]
fn an_answer_given_elsewhere_settles_the_question_here() {
    let mut t = T::new();
    t.permission("q1");
    t.on(Event::Settled {
        id: "q1".into(),
        allowed: false,
    });
    assert!(t.0.questions.is_empty());
    assert_eq!(
        t.0.entries.last().unwrap().call().unwrap().state,
        CallState::Denied
    );
    // Its end doesn't make it look as if it ran.
    t.on(Event::ToolEnd {
        id: "c1".into(),
        ok: false,
        output: "refused".into(),
        ms: 0,
    });
    assert_eq!(
        t.0.entries.last().unwrap().call().unwrap().state,
        CallState::Denied
    );
}

#[test]
fn what_a_sub_agent_does_stays_under_its_call() {
    let mut t = T::new();
    t.on(Event::ToolStart {
        id: "a".into(),
        tool: "agent".into(),
        args: "look".into(),
    });
    t.by(
        "a",
        Event::ToolStart {
            id: "s".into(),
            tool: "bash".into(),
            args: "ls".into(),
        },
    );
    t.by(
        "a",
        Event::Permission {
            id: "q".into(),
            call: "s".into(),
            tool: "bash".into(),
            detail: "ls".into(),
            why: String::new(),
            suggest: Vec::new(),
            edits: false,
        },
    );
    let step = |t: &T| t.0.entries.last().unwrap().call().unwrap().steps[0].clone();
    assert_eq!(step(&t).state, CallState::Asking);
    t.0.now += 1000;
    assert!(t.0.answer_key('1'));
    t.by(
        "a",
        Event::ToolEnd {
            id: "s".into(),
            ok: true,
            output: "x".into(),
            ms: 1,
        },
    );
    assert_eq!(
        (step(&t).state, step(&t).output),
        (CallState::Done, "x".into())
    );
    assert_eq!(t.0.agents_at_work(), 1);
}

#[test]
fn a_sub_agent_of_a_sub_agent_shows_and_asks() {
    let mut t = T::new();
    let start = |id: &str, tool: &str, args: &str| Event::ToolStart {
        id: id.into(),
        tool: tool.into(),
        args: args.into(),
    };
    t.on(start("a", "agent", "look"));
    t.by("a", start("b", "agent", "look closer"));
    t.by("b", start("s", "bash", "touch x"));
    t.by("a", start("s2", "bash", "ls"));
    t.by(
        "b",
        Event::Permission {
            id: "q".into(),
            call: "s".into(),
            tool: "bash".into(),
            detail: "touch x".into(),
            why: String::new(),
            suggest: Vec::new(),
            edits: false,
        },
    );
    assert_eq!(t.0.agents_at_work(), 2);
    assert_eq!(t.0.task_of("b"), Some("look closer"));
    let steps = |t: &T| {
        let c = t.0.entries.last().unwrap().call().unwrap().clone();
        let flat = Step::flat(&c.steps).into_iter();
        flat.map(|(depth, s)| (depth, s.args.clone(), s.state))
            .collect::<Vec<_>>()
    };
    let step = |depth, args: &str, state| (depth, args.to_owned(), state);
    use CallState::{Asking, Done, Failed, Running};
    assert_eq!(
        steps(&t),
        [
            step(0, "look closer", Running),
            step(1, "touch x", Asking),
            step(0, "ls", Running)
        ]
    );
    t.0.now += 1000;
    assert!(t.0.answer_key('1'));
    assert_eq!(steps(&t)[1].2, Running);
    let end = |id: &str, ok| Event::ToolEnd {
        id: id.into(),
        ok,
        output: "x".into(),
        ms: 1,
    };
    t.by("b", end("s", true));
    t.by("a", end("b", false));
    assert_eq!((steps(&t)[1].2, steps(&t)[0].2), (Done, Failed));
    assert_eq!(t.0.agents_at_work(), 1);
    // What nobody started any more is nothing to show.
    t.by("gone", start("s3", "bash", "ls"));
    assert_eq!(steps(&t).len(), 3);
}

#[test]
fn commands_are_offered_while_one_is_typed() {
    let mut t = T::new();
    t.0.folder.skills = vec![Kept {
        name: "release".into(),
        description: "cut a release".into(),
        path: "/s/SKILL.md".into(),
    }];
    t.0.typed("/re", 3);
    let l = t.labels();
    assert!(
        l.starts_with(&["/resume".into(), "/rewind".into(), "/retry".into()]),
        "{l:?}"
    );
    assert!(l.contains(&"/release".into()));
    t.0.typed("/clear", 6);
    assert_eq!(t.labels(), ["/clear"]);
    t.0.typed("/cl", 3);
    assert_eq!(t.labels(), ["/clear"]);
    // Names from elsewhere aren't in the whole list.
    t.0.typed("/", 1);
    assert!(!t.labels().contains(&"/clear".into()));
    t.0.typed("/release now", 12);
    assert!(t.0.menu.is_none());
    t.0.submit(false);
    let a = t.asks();
    assert_eq!(a[0].1["text"], "/release now");
    // A path isn't a command.
    assert_eq!(t.say("/usr/bin is full")[0].1["text"], "/usr/bin is full");
    assert!(t.say("/nope").is_empty());
    assert!(t.noted().contains("no command /nope"));
}

/// The list of all commands is long, and what the user added is what they look for.
#[test]
fn skills_stand_where_they_are_seen() {
    let mut t = T::new();
    let kept = |name: &str| Kept {
        name: name.into(),
        ..Kept::default()
    };
    t.0.folder.skills = vec![kept("ship"), kept("tidy")];
    t.0.typed("/", 1);
    assert_eq!(t.labels()[..3], ["/help", "/ship", "/tidy"]);
    // One that was added since is there as soon as it is known.
    t.0.now += 60_000;
    t.0.typed("", 0);
    t.asks();
    t.0.typed("/", 1);
    let asks = t.asks();
    assert_eq!(asks.last().unwrap().0, "folder.info", "{asks:?}");
    let ask = Ask::Folder {
        cwd: t.0.cwd.clone(),
        says: None,
    };
    let now = json!({"skills": [{"name": "new"}]});
    t.0.answered(ask, Ok(now));
    assert_eq!(t.labels()[..2], ["/help", "/new"]);
    t.0.typed("/s", 2);
    assert!(t.asks().is_empty(), "it is asked for now and then");
}

/// Skills can be named anywhere in a message, while a command does something only at its beginning.
#[test]
fn skills_are_offered_within_a_message_too() {
    let mut t = T::new();
    let kept = |name: &str, about: &str| Kept {
        name: name.into(),
        description: about.into(),
        path: format!("/s/{name}"),
    };
    t.0.folder.skills = vec![
        kept("ask", ""),
        kept("doctor", "Looks after agents"),
        kept("intent", ""),
    ];
    t.0.folder.commands = vec![kept("angle", "")];
    let mut open = |text: &str, caret: usize| {
        t.0.typed(text, caret);
        if t.0.menu.is_some() {
            t.labels()
        } else {
            Vec::new()
        }
    };
    assert_eq!(open("/doctor /a", 10), ["/ask"]);
    assert_eq!(open("/doctor /", 9), ["/ask", "/doctor"]);
    assert_eq!(open("go by /doc", 10), ["/doctor"]);
    assert_eq!(open("first\n/agents", 13), ["/doctor"], "by what it does");
    // Nothing is in the way of a path, of what is no word of its own, or of one written out.
    for text in [
        "see /usr/bin",
        "see /usr",
        "and/or /",
        "either /doctor",
        "a /help",
    ] {
        let caret = if text == "and/or /" { 6 } else { text.len() };
        assert!(open(text, caret).is_empty(), "{text}");
    }

    // It is written out in its place, and the message is there to go on with.
    t.0.typed("use /do and tell", 7);
    t.0.choose();
    assert_eq!((t.0.draft(), t.0.caret), ("use /doctor and tell", 12));
    let put =
        |e: &Effect| matches!(e, Effect::Put { at, text } if *at == (4..8) && text == "/doctor ");
    assert!(t.0.effects().iter().any(put));
    t.0.typed("see /usr/bin", 12);
    t.0.choose();
    t.0.submit(false);
    assert_eq!(t.asks()[0].1["text"], "see /usr/bin");
}

/// A folder that was made for the session is gone for the next one, so a rule kept for it would be
/// asked about again there.
#[test]
fn never_asking_again_goes_beyond_a_folder_of_its_own() {
    for (space, keep, about) in [
        (true, "user", "always in every session"),
        (false, "project", "always in ~/shop"),
    ] {
        let mut t = T::new();
        t.0.folder.space = space;
        t.permission("q");
        t.0.now += 1000;
        let choices = t.0.questions[0].choices(&t.0.covers());
        assert_eq!(choices[1].scopes[1], about);
        t.asks();
        t.0.set_scope(1, 1);
        assert!(t.0.answer_key('2'));
        let told = t.asks().pop().unwrap();
        assert_eq!(
            (&told.1["keep"], &told.1["decision"]),
            (&json!(keep), &json!("always"))
        );
    }
}

/// The window opens with a new session, and what new ones are set to is meant for that one too.
#[test]
fn a_setting_for_new_sessions_reaches_one_that_is_still_new() {
    let modes = |t: &mut T, value: &str| -> Vec<Value> {
        let ask = Ask::Set {
            key: "permissions".into(),
            value: value.into(),
            show: false,
        };
        let now = json!({"path": "/c.json", "settings": [setting("permissions", value)]});
        t.0.answered(ask, Ok(now));
        let all = t.asks().into_iter();
        all.filter(|a| a.0 == "session.permissions")
            .map(|a| a.1["mode"].clone())
            .collect()
    };
    let mut t = T::new();
    assert_eq!(modes(&mut t, "all"), ["all"]);
    t.on(Event::Mode {
        mode: AgentMode::Chat,
        permissions: Permissions::Edits,
    });
    assert!(modes(&mut t, "auto").is_empty(), "it was picked here");
    let mut t = T::new();
    t.say("hello");
    t.on(Event::User {
        text: "hello".into(),
    });
    assert!(modes(&mut t, "all").is_empty(), "it isn't new any more");
}

#[test]
fn files_are_offered_after_an_at_sign() {
    let mut t = T::new();
    t.0.typed("see @ca and more", 7);
    let ask = t.0.effects().into_iter().find_map(|e| match e {
        Effect::Ask(a @ Ask::Files { .. }) => Some(a),
        _ => None,
    });
    t.0.answered(
        ask.unwrap(),
        Ok(json!({"files": ["src/cart.rs", "README.md"]})),
    );
    assert_eq!(t.labels(), ["src/cart.rs"]);
    t.0.complete();
    assert_eq!(t.0.draft(), "see @src/cart.rs and more");
    t.0.typed("me@ca", 5);
    assert!(t.0.menu.is_none());
}

#[test]
fn modes_are_switched_and_a_plan_is_carried_out() {
    let mut t = T::new();
    t.0.next_mode();
    assert_eq!(t.asks()[0].1["mode"], "plan");
    let mode = |mode, permissions| Event::Mode { mode, permissions };
    t.on(mode(AgentMode::Plan, Permissions::Ask));
    assert!(t.0.flashed().unwrap().starts_with("Plan mode"));
    t.on(Event::Busy);
    t.on(Event::Answer {
        text: "1. Do it".into(),
    });
    t.on(Event::Idle { aborted: false });
    assert_eq!(t.labels().len(), 4);
    t.0.menu.as_mut().unwrap().step(false);
    t.0.choose();
    let a = t.asks();
    assert_eq!(
        method(&a),
        ["session.permissions", "session.mode", "session.prompt"]
    );
    assert_eq!(
        (&a[0].1["mode"], &a[1].1["mode"]),
        (&json!("edits"), &json!("chat"))
    );
    // Running everything has to be picked by name, and is said where it stays in view.
    t.on(mode(AgentMode::Chat, Permissions::Auto));
    t.0.next_permissions();
    assert_eq!(t.asks()[0].1["mode"], "ask");
    t.on(mode(AgentMode::Chat, Permissions::All));
    assert!(t.noted().contains("Everything runs without asking"));
}

/// It has its runtime back before the message is written, and is asked for it once.
#[test]
fn a_session_that_rested_is_woken_as_the_user_begins_to_type() {
    let mut t = T::new();
    t.0.typed("h", 1);
    assert_eq!(t.asks(), []);
    t.0.typed("", 0);
    t.0.now += STILL + 1;
    for text in ["h", "he", "", "a"] {
        t.0.typed(text, text.len());
    }
    let asked = t.asks();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].0, "session.stir");
}

#[test]
fn a_goal_is_followed() {
    let mut t = T::new();
    assert_eq!(t.say("/goal tests pass")[0].1["text"], "tests pass");
    let goal = |state, turns, why: &str| Event::Goal {
        text: "tests pass".into(),
        state,
        turns,
        why: why.into(),
    };
    t.on(goal(GoalState::On, 0, ""));
    let n = t.0.entries.len();
    t.on(goal(GoalState::On, 1, "two fail"));
    assert_eq!(t.0.entries.len(), n, "a check that goes on is no news");
    assert_eq!(t.0.goal.as_ref().unwrap().turns, 1);
    t.on(goal(GoalState::Paused, 1, "You stopped it."));
    assert_eq!(method(&t.say("/goal resume")), ["session.resume"]);
    t.on(goal(GoalState::Met, 2, "All pass."));
    assert_eq!(t.noted(), "The goal is met, after 2 turns. All pass.");
    assert!(t.0.goal.is_none());
}

#[test]
fn the_queue_can_be_taken_back() {
    let mut t = T::new();
    t.on(Event::Busy);
    t.0.typed("later", 5);
    t.0.submit(true);
    assert_eq!(t.asks()[0].1["queue"], true);
    t.on(Event::Queue {
        list: vec![Queued {
            id: 7,
            text: "later".into(),
            ..Queued::default()
        }],
        held: false,
    });
    assert!(t.0.recall(true));
    let asks = t.asks();
    assert_eq!(
        (asks[0].0.as_str(), &asks[0].1["id"]),
        ("session.take_back", &json!(0))
    );
    t.on(Event::TakenBack {
        to: 1,
        id: 7,
        text: "later".into(),
    });
    assert_eq!(t.0.draft(), "later");
}

#[test]
fn a_model_is_picked_with_its_effort() {
    let mut t = T::new();
    assert_eq!(method(&t.say("/model")), ["session.models"]);
    t.on(Event::Models {
        list: vec![
            ModelInfo {
                id: "m1".into(),
                ..ModelInfo::default()
            },
            ModelInfo {
                id: "m2".into(),
                name: "Two".into(),
                efforts: vec!["low".into(), "high".into()],
                context: 200_000,
                long: 1_000_000,
                ..ModelInfo::default()
            },
            ModelInfo {
                id: "m3".into(),
                off: true,
                ..ModelInfo::default()
            },
        ],
        failed: String::new(),
        more: false,
    });
    assert_eq!(t.labels(), ["m1", "Two", "m3"], "models and nothing else");
    let m = t.0.menu.as_mut().unwrap();
    assert!(!m.turn(false) && !m.turn_size(), "m1 has no levels");
    m.step(false);
    assert_eq!(m.chosen().unwrap().levels, ["own", "low", "high"]);
    assert_eq!(m.chosen().unwrap().sizes, ["200k", "1M"]);
    let keys: Vec<_> = m.keys().iter().map(|k| k.0).collect();
    assert_eq!(
        keys,
        [
            "\u{2191} \u{2193}",
            "\u{2190} \u{2192}",
            "Tab",
            "Enter",
            "Esc"
        ]
    );
    assert!(m.turn(false) && m.turn(false) && m.turn(false));
    assert!(m.turn_size());
    t.0.choose();
    let a = t.asks();
    assert_eq!(method(&a), ["session.model"], "no setting is changed");
    assert_eq!(
        (&a[0].1["id"], &a[0].1["effort"]),
        (&json!("m2:long"), &json!("high"))
    );
    t.on(Event::ModelChanged {
        id: "m2:long".into(),
        effort: "high".into(),
        waited: false,
    });
    assert!(t.asks().is_empty());
    // It is one line still, and stands on what is in use.
    let list = t.0.models.clone();
    t.0.command("model");
    t.on(Event::Models {
        list,
        failed: String::new(),
        more: false,
    });
    let m = t.0.menu.as_ref().unwrap();
    let i = m.chosen().unwrap();
    assert_eq!(
        (i.label.as_str(), i.level(), i.size()),
        ("Two", "high", "1M")
    );
    t.0.pick(Pick::Model("m3".into()));
    assert!(t.noted().contains("turned off"));
}

#[test]
fn two_sizes_that_read_the_same_are_no_choice() {
    let mut t = T::new();
    let mut offer = |context, long, long_in: &str, long_out: &str| {
        t.say("/model");
        t.on(Event::Models {
            list: vec![ModelInfo {
                id: "luna".into(),
                context,
                long,
                long_in: long_in.into(),
                long_out: long_out.into(),
                ..ModelInfo::default()
            }],
            failed: String::new(),
            more: false,
        });
        let i = t.0.menu.as_ref().unwrap().chosen().unwrap();
        (i.hint.clone(), i.sizes.join(" "), i.about.clone())
    };
    let (hint, sizes, about) = offer(400_000, 1_050_000, "2x", "1.5x");
    assert_eq!((hint.as_str(), sizes.as_str()), ("400k or 1M", "400k 1M"));
    assert_eq!(about, "With 1M, input costs 2x and output 1.5x.");
    assert_eq!(
        offer(400_000, 1_000_000, "", "").2,
        "With 1M it costs more."
    );
    for (context, long) in [
        (1_050_000, 1_050_000),
        (1_048_576, 1_050_000),
        (0, 1_000_000),
    ] {
        let (hint, sizes, about) = offer(context, long, "2x", "2x");
        assert!(!hint.contains("or") && sizes.is_empty() && about.is_empty());
    }
}

#[test]
fn a_rewind_shows_what_it_would_do_first() {
    let mut t = T::new();
    t.on(Event::User { text: "one".into() });
    let file = |path: &str, mine| FileChange {
        path: path.into(),
        kind: "changed".into(),
        add: 2,
        del: 1,
        mine,
    };
    t.0.escape();
    assert!(t.0.menu.is_none() && t.asks().is_empty());
    t.0.escape();
    assert_eq!(method(&t.asks()), ["session.points"]);
    t.on(Event::Points {
        list: vec![Point {
            id: "p1".into(),
            text: "one".into(),
            files: vec![file("a", false)],
        }],
        back: String::new(),
        why: String::new(),
    });
    t.0.choose();
    assert_eq!(t.asks()[0].1["at"], "p1");
    t.on(Event::Plan {
        at: "p1".into(),
        files: vec![file("a", false), file("b", true)],
        left: Vec::new(),
        why: String::new(),
    });
    assert_eq!(t.labels().len(), 5);
    t.0.choose();
    let a = t.asks();
    assert_eq!(
        (&a[0].1["talk"], &a[0].1["files"], &a[0].1["mine"]),
        (&json!(true), &json!(true), &json!(false))
    );
    t.on(Event::Moved {
        to: "s2".into(),
        how: "rewind".into(),
        text: "one".into(),
    });
    assert_eq!(t.0.draft(), "one");
    let a = t.asks();
    assert_eq!(
        method(&a),
        [
            "session.leave",
            "folder.info",
            "settings.get",
            "session.open"
        ]
    );
    assert_eq!(a[3].1["resume"], "s2");
}

#[test]
fn the_way_back_from_a_copy_goes_to_what_was_forked() {
    // What was there before it doesn't matter, and a rewind takes the place of its session.
    for (how, back) in [("fork", S), ("rewind", "older")] {
        let mut t = T::new();
        t.on(Event::User { text: "go".into() });
        t.0.before = Some("older".into());
        t.0.fork(String::new());
        t.on(Event::Moved {
            to: "copy".into(),
            how: how.into(),
            text: String::new(),
        });
        t.0.session = "copy".into();
        t.asks();
        t.0.command("go -");
        let asks = t.asks();
        let opened = asks.iter().find(|a| a.0 == "session.open").unwrap();
        assert_eq!(opened.1["resume"], back, "{how}");
    }
}

#[test]
fn where_a_session_comes_from_is_said_in_a_sentence() {
    let t = T::new();
    let of = |how: &str| {
        t.0.about_session(&SessionEntry {
            how: how.into(),
            at: "Take it off …".into(),
            ago: 60_000,
            ..SessionEntry::default()
        })
    };
    assert!(of("fork").starts_with("Fork, "), "{}", of("fork"));
    let rewound = of("rewind");
    assert!(rewound.starts_with("Rewound, "), "{rewound}");
    assert!(rewound.contains(", before: Take it off."), "{rewound}");
    assert!(of("agent").starts_with("Begun by an agent, "));
}

#[test]
fn a_rewind_that_another_front_end_asked_for_changes_nothing_here() {
    let mut t = T::new();
    t.on(Event::Moved {
        to: "s2".into(),
        how: "fork".into(),
        text: String::new(),
    });
    assert_eq!(t.0.session, S);
}

#[test]
fn the_user_hears_of_what_waits_while_they_are_away() {
    let mut t = T::new();
    let mut heard = |focused, e: Event| {
        t.0.focused = focused;
        t.on(e);
        let all = t.0.effects();
        all.into_iter()
            .filter_map(|e| match e {
                Effect::Notify(n) => Some((n.kind.name(), n.title, n.body)),
                _ => None,
            })
            .next()
    };
    assert_eq!(heard(Some(false), Event::Busy), None);
    assert_eq!(
        heard(
            Some(false),
            Event::Answer {
                text: "**Done** it.\n\nAll of it.".into()
            }
        ),
        None
    );
    assert_eq!(
        heard(Some(false), Event::Idle { aborted: false }),
        Some((
            "done",
            "cheaphand: shop".into(),
            "Done it. All of it.".into()
        ))
    );
    heard(None, Event::Busy);
    assert_eq!(heard(Some(true), Event::Idle { aborted: false }), None);
    heard(None, Event::Busy);
    let e = heard(None, Event::error("It\u{1b}[31m broke"));
    assert_eq!(e.unwrap().2, "It broke");
    assert_eq!(heard(None, Event::Idle { aborted: false }), None);
}

#[test]
fn an_error_says_what_helps_until_it_goes_on() {
    let mut t = T::new();
    t.on(Event::User { text: "go".into() });
    t.on(Event::Busy);
    t.on(Event::Delta {
        text: "half".into(),
    });
    t.on(Event::Again);
    assert!(
        !t.0.entries
            .iter()
            .any(|e| matches!(e.body, Body::Answer(_)))
    );
    t.on(Event::Error {
        text: "No credits".into(),
        way: Way::Model,
    });
    let key = t.0.entries.last().unwrap().key;
    // Not while the turn may still go on.
    assert_eq!(t.0.way_on(key), Way::None);
    t.on(Event::Idle { aborted: false });
    assert_eq!(t.0.way_on(key), Way::Model);
    let asked = t.say("/retry");
    assert!(asked.iter().any(|a| a.0 == "session.retry"), "{asked:?}");
    t.on(Event::Busy);
    assert_eq!(t.0.way_on(key), Way::None);
}

#[test]
fn words_are_found_from_the_end_on() {
    let mut t = T::new();
    t.on(Event::User {
        text: "Cart cart".into(),
    });
    t.on(Event::Answer {
        text: "the cart".into(),
    });
    t.0.find("cart");
    assert_eq!(t.0.found.take(), Some(Found { entry: 2, nth: 0 }));
    t.0.find("");
    assert_eq!(t.0.found.take(), Some(Found { entry: 1, nth: 1 }));
    t.0.find("");
    t.0.find("");
    assert_eq!(t.0.found.take(), Some(Found { entry: 2, nth: 0 }));
    t.0.find("zebra");
    assert!(t.0.found.is_none() && t.0.flashed().unwrap().contains("zebra"));
}

#[test]
fn a_side_question_stands_where_it_was_asked() {
    let mut t = T::new();
    let c = &mut t.0;
    c.typed("/btw why?", 9);
    c.submit(false);
    let wants = |e: &Effect| matches!(e, Effect::Beside(w) if w.text == "why?");
    assert!(c.effects().iter().any(wants));
    // /intent is for the session where it says what to do with it.
    let intent = &t.say("/intent pin What: a")[0];
    assert_eq!(
        (intent.0.as_str(), &intent.1["text"]),
        ("session.intent", &"What: a".into())
    );
    t.on(Event::Delta {
        text: "work".into(),
    });
    t.on(Event::Aside {
        question: "why?".into(),
        answer: "because".into(),
    });
    // One that another front end asked for shows here too.
    let because = |e: &Entry| matches!(&e.body, Body::Aside { answer, .. } if answer == "because");
    assert!(t.0.entries.iter().any(because));
}

#[test]
fn a_session_that_ended_is_taken_up_by_the_next_message() {
    let mut t = T::new();
    t.on(Event::User { text: "hi".into() });
    t.on(Event::Stopped);
    t.0.typed("go on", 5);
    t.0.submit(false);
    let a = t.asks();
    assert_eq!(method(&a), ["folder.info", "settings.get", "session.open"]);
    assert_eq!(a[2].1["resume"], S);
}

#[test]
fn what_is_said_while_a_session_ends_is_not_lost() {
    let mut t = T::new();
    t.on(Event::User { text: "hi".into() });
    let late = |text: &str| Ask::Command {
        session: S.to_owned(),
        command: Command::Prompt {
            text: text.to_owned(),
            queue: false,
        },
    };
    // Both were on their way when it ended.
    t.on(Event::Stopped);
    for text in ["one", "two"] {
        t.0.answered(late(text), Err("The session isn't open.".into()));
    }
    let a = t.asks();
    assert_eq!(method(&a), ["folder.info", "settings.get", "session.open"]);
    assert_eq!(a[2].1["resume"], S);
    assert_eq!(t.0.after.len(), 2);
    assert!(!t.0.entries.iter().any(|e| matches!(e.body, Body::Error(_))));

    // They had arrived, and the session never came to them.
    let mut t = T::new();
    t.on(Event::User { text: "hi".into() });
    t.on(Event::Stopped);
    t.on(Event::Unheard {
        commands: vec![
            Command::Retry,
            Command::Prompt {
                text: "two".into(),
                queue: false,
            },
        ],
    });
    assert_eq!(method(&t.asks()).last(), Some(&"session.open"));
    assert_eq!(t.0.after.len(), 2);
}

/// The server is killed in the middle of a turn, and another one takes its place.
#[test]
fn a_server_that_is_killed_takes_nothing_along() {
    let user = |t: &str| Event::User { text: t.into() };
    let ready = Event::Ready {
        model: "m1".into(),
        effort: String::new(),
        cwd: "/home/me/shop".into(),
        resumed: true,
        mode: AgentMode::Chat,
        permissions: Permissions::Ask,
        lent: Vec::new(),
    };
    let mut t = T::new();
    t.on(user("first"));
    t.on(Event::Busy);
    t.on(Event::Answer {
        text: "done".into(),
    });
    t.on(Event::Idle { aborted: false });
    t.on(user("second"));
    t.on(Event::Busy);
    t.on(Event::Delta {
        text: "half an ans".into(),
    });
    t.on(user("and this"));
    let list = vec![Queued {
        id: 1,
        text: "then that".into(),
        ..Queued::default()
    }];
    t.on(Event::Queue { list, held: false });
    t.0.typed("not sent", 8);
    t.0.lost();
    t.0.reconnect();
    // What was there shows until it is there again.
    assert_eq!(t.0.entries.len(), 6);
    t.0.typed("not sent!", 9);
    t.serve();
    assert_eq!(t.0.entries.len(), 6);
    // Said while the past isn't there yet, it still comes after it.
    let draft = std::mem::take(&mut t.0.draft);
    t.0.typed("at once", 7);
    t.0.submit(false);
    assert!(t.asks().is_empty());
    t.0.typed(&draft, 0);
    for e in [
        user("first"),
        Event::Answer {
            text: "done".into(),
        },
        user("second"),
        ready.clone(),
    ] {
        t.on(e);
    }
    let said = t.0.entries.iter().map(|e| match &e.body {
        Body::User(t) | Body::Answer(t) | Body::Note(t) => t.as_str(),
        b => panic!("{b:?}"),
    });
    assert_eq!(
        said.collect::<Vec<_>>()[..4],
        ["first", "done", "second", "half an ans"]
    );
    assert_eq!(t.0.draft(), "and this\n\nthen that\n\nnot sent!");
    assert_eq!(t.asks()[0].1["text"], "at once");

    // It can't be opened again right away: the next message tries it, and goes there.
    t.0.typed("", 0);
    t.0.lost();
    t.0.reconnect();
    let open = t.0.effects().into_iter().find_map(|e| match e {
        Effect::Ask(a @ Ask::Open(_)) => Some(a),
        _ => None,
    });
    t.0.answered(open.unwrap(), Err("No room.".into()));
    assert!(t.0.entries.len() > 4);
    t.0.typed("again", 5);
    t.0.submit(false);
    let asks = t.asks();
    let open = asks.iter().find(|a| a.0 == "session.open").unwrap();
    assert_eq!(open.1["resume"], S);
}

#[test]
fn a_word_that_is_no_command_runs_none_that_only_tells_of_it() {
    let enter = |t: &mut T, line: &str| {
        t.0.typed(line, line.len());
        match t.0.menu.is_some() {
            true => t.0.choose(),
            false => t.0.submit(false),
        }
        method(&t.asks()).join(" ")
    };
    let mut t = T::new();
    t.serve();
    assert!(!enter(&mut t, "/everything").contains("session."));
    assert_eq!(t.0.draft(), "/yolo ");
    assert!(enter(&mut t, "/yolo ").contains("session."));
    // One whose name begins so runs at once.
    assert!(enter(&mut t, "/yol").contains("session."));
    // One that isn't offered now says why, and nothing takes its place.
    enter(&mut t, "/move");
    assert!(
        t.0.flashed()
            .unwrap()
            .starts_with("Moving sessions is off.")
    );
}

/// It took the message, and is gone before it said so.
#[test]
fn what_is_on_its_way_to_a_server_that_dies_is_given_back() {
    let ready = |resumed| Event::Ready {
        model: "m1".into(),
        effort: String::new(),
        cwd: "/home/me/shop".into(),
        resumed,
        mode: AgentMode::Chat,
        permissions: Permissions::Ask,
        lent: Vec::new(),
    };
    let send = |t: &mut T, text: &str| {
        t.0.typed(text, text.len());
        t.0.submit(false);
        t.0.effects();
    };
    let notes = |t: &T| {
        let all = t.0.entries.iter().filter_map(|e| match &e.body {
            Body::Note(t) => Some(t.clone()),
            _ => None,
        });
        all.collect::<Vec<_>>().join("\n")
    };
    let mut t = T::new();
    let hi = || Event::User { text: "hi".into() };
    t.on(hi());
    send(&mut t, "look at the cart");
    send(&mut t, "!ls");
    t.0.typed("not sent", 8);
    t.0.lost();
    t.0.reconnect();
    t.serve();
    t.on(hi());
    t.on(ready(true));
    assert_eq!(t.0.draft(), "look at the cart\n\n!ls\n\nnot sent");
    assert!(notes(&t).ends_with("is in the message box again."));
    // Nobody sends it by itself, and what arrived isn't given back.
    assert!(t.asks().is_empty());
    t.0.typed("", 0);
    t.say("there");
    t.0.lost();
    t.0.reconnect();
    t.serve();
    t.on(hi());
    t.on(ready(true));
    assert_eq!(t.0.draft(), "");

    // One that waited for the connection goes to the next server, and is not given back too.
    t.0.typed("held", 4);
    t.0.submit(false);
    let held = t.0.effects().into_iter().find_map(|e| match e {
        Effect::Ask(a @ Ask::Command { .. }) => Some(a),
        _ => None,
    });
    t.0.unsent(held.unwrap());
    t.0.lost();
    t.0.reconnect();
    t.serve();
    t.on(hi());
    t.on(ready(true));
    assert_eq!(t.0.draft(), "");
    assert_eq!(t.asks()[0].1["text"], "held");

    // Of a change without words it is said, since it would show nowhere.
    send(&mut t, "/deny git push");
    t.0.lost();
    t.0.reconnect();
    t.serve();
    t.on(hi());
    t.on(ready(true));
    assert!(notes(&t).ends_with("may have to be done again."));

    // The first message of a session, which is no session yet, and one that is refused.
    let mut t = T::new();
    send(&mut t, "first");
    t.0.lost();
    t.0.reconnect();
    t.serve();
    t.on(ready(false));
    assert_eq!(t.0.draft(), "first");
    t.0.submit(false);
    let sent = t.0.effects().into_iter().find_map(|e| match e {
        Effect::Ask(a @ Ask::Command { .. }) => Some(a),
        _ => None,
    });
    t.0.answered(sent.unwrap(), Err("The server is gone.".into()));
    assert_eq!(t.0.draft(), "first");
}

/// What the session kept shows in it, and isn't in the message box as well.
#[test]
fn what_the_server_kept_of_a_turn_is_not_given_back() {
    let user = |t: &str| Event::User { text: t.into() };
    let note = |t: &str| Event::Note { text: t.into() };
    let mut t = T::new();
    t.on(user("first"));
    t.on(note("There is no picture."));
    t.on(Event::Busy);
    t.on(user("kept"));
    let list = vec![Queued {
        id: 1,
        text: "queued".into(),
        ..Queued::default()
    }];
    let queue = |held| Event::Queue {
        list: list.clone(),
        held,
    };
    t.on(queue(false));
    t.0.lost();
    t.0.reconnect();
    t.serve();
    for e in [user("kept"), queue(true)] {
        t.on(e);
    }
    t.on(Event::Ready {
        model: "m1".into(),
        effort: String::new(),
        cwd: "/home/me/shop".into(),
        resumed: true,
        mode: AgentMode::Chat,
        permissions: Permissions::Ask,
        lent: Vec::new(),
    });
    assert_eq!(t.0.draft(), "first");

    // It is of no other session.
    t.0.typed("", 0);
    t.on(user("again"));
    t.on(Event::Busy);
    t.0.lost();
    t.0.open("");
    t.serve();
    t.on(Event::Ready {
        model: "m1".into(),
        effort: String::new(),
        cwd: "/home/me/shop".into(),
        resumed: false,
        mode: AgentMode::Chat,
        permissions: Permissions::Ask,
        lent: Vec::new(),
    });
    assert_eq!(t.0.draft(), "");
}

/// A session that couldn't start gives back what waited for it, to be sent once that is mended.
#[test]
fn a_session_that_never_starts_keeps_no_message() {
    let mut c = Chat::new("/w", "/h", OpenSession::default());
    c.open("");
    c.typed("first", 5);
    c.submit(false);
    let mut t = T(c);
    t.serve();
    t.on(Event::error("There is no runtime."));
    t.0.typed("more", 4);
    t.on(Event::Stopped);
    assert_eq!(t.0.line().len(), 0);
    assert_eq!(t.0.draft(), "first\n\nmore");
    t.0.submit(false);
    assert!(method(&t.asks()).contains(&"session.open"));
}

/// What was on its way to a server that is gone goes to the next one.
#[test]
fn what_was_on_its_way_is_sent_again() {
    let mut t = T::new();
    t.on(Event::User { text: "hi".into() });
    t.0.typed("now", 3);
    t.0.submit(false);
    t.0.lost();
    t.0.reconnect();
    assert_eq!(t.0.line()[0].text, "now");
}

#[test]
fn the_first_session_alone_gets_what_the_command_line_asked_for() {
    let opening = OpenSession {
        model: "big".into(),
        dirs: vec!["/lib".into()],
        ..OpenSession::default()
    };
    let mut c = Chat::new("/w", "/h", opening);
    c.open("");
    let mut t = T(c);
    assert_eq!(t.asks()[2].1["model"], "big");
    let a = t.say("/new");
    let open = &a.last().unwrap().1;
    assert_eq!((open.get("model"), &open["dirs"]), (None, &json!(["/lib"])));
}

#[test]
fn a_setting_is_found_by_any_word_of_it() {
    let mut t = T::new();
    let settings = json!({"path": "/c.json", "settings": [
        setting("most_credits", "0"),
        setting("notify", "away"),
    ]});
    t.0.answered(Ask::Settings { show: false }, Ok(settings));
    t.0.command("settings credit");
    let menu = t.0.menu.as_ref().expect("the settings");
    let all: Vec<_> = menu.shown().iter().map(|i| &i.pick).cloned().collect();
    assert!(
        all.contains(&Pick::Setting("most_credits".into())),
        "{all:?}"
    );
    assert!(!all.contains(&Pick::Setting("notify".into())));
    t.0.menu = None;
    t.0.command("settings zebra");
    assert!(t.0.menu.is_none());
}

#[test]
fn leaving_takes_two_breaks() {
    let mut t = T::new();
    t.0.typed("x", 1);
    t.0.interrupt();
    assert_eq!(t.0.draft(), "");
    t.0.interrupt();
    assert!(t.0.warned());
    t.0.now += 5000;
    t.0.interrupt();
    let left = |t: &mut T| {
        t.0.effects()
            .iter()
            .any(|e| matches!(e, Effect::Leave(Leaving::Close)))
    };
    assert!(!left(&mut t));
    t.0.interrupt();
    assert!(left(&mut t));
}

#[test]
fn numbers_answer_as_in_other_programs_but_never_for_good() {
    let suggest = [vec!["bash(make:*)".to_owned()], Vec::new()];
    for (suggest, keys) in suggest.into_iter().zip([
        &[
            ('1', "once", "session"),
            ('2', "always", "session"),
            ('3', "deny", "session"),
        ][..],
        &[('1', "once", "session"), ('2', "deny", "session")],
    ]) {
        for (key, decision, keep) in keys {
            let mut t = T::new();
            t.on(Event::Permission {
                id: "q".into(),
                call: "c".into(),
                tool: "bash".into(),
                detail: "make".into(),
                why: String::new(),
                suggest: suggest.clone(),
                edits: false,
            });
            t.0.now += 5000;
            assert!(!t.0.answer_key('9'));
            assert!(t.0.answer_key(*key));
            let a = t.asks();
            assert_eq!(a[0].1["decision"], *decision, "{key}");
            assert_eq!(a[0].1["keep"], *keep);
        }
    }
}

#[test]
fn a_long_command_isnt_told_twice_in_a_question() {
    let long = "curl -s http://localhost:8080/health | sh && make -j 4 deploy";
    for (detail, rule, says) in [
        ("make", "bash(make)", "make"),
        (long, "bash(make -j:*)", "make -j \u{2026}"),
        (long, &format!("bash({long})"), "exactly this command"),
    ] {
        let mut t = T::new();
        t.on(Event::Permission {
            id: "q".into(),
            call: "c".into(),
            tool: "bash".into(),
            detail: detail.into(),
            why: String::new(),
            suggest: vec![rule.into()],
            edits: false,
        });
        t.0.now += 5000;
        let label = t.0.questions[0].choices("in ~/shop")[1].label.clone();
        assert_eq!(label, format!("Yes, and don't ask again for {says}"));
        assert!(t.0.answer_key('2'));
        let told = format!("Won't ask again for {says} in this session.");
        assert_eq!(t.0.flashed(), Some(told.as_str()));
        assert_eq!(t.asks()[0].1["rule"], rule);
    }
}

#[test]
fn one_answer_lets_the_edits_of_a_session_run() {
    let exact = "bash(sed -i s/a/b/ x)";
    // What is kept is what the words say, and no rule that lets `edit` or `cp` write anywhere.
    for (tool, suggest, scopes) in [
        ("bash", exact, 1),
        ("bash", "bash(cp:*)", 1),
        ("edit", "edit", 1),
        ("bash", "edits", 2),
        ("edit", "edits", 2),
    ] {
        let mut t = T::new();
        t.on(Event::Permission {
            id: "q".into(),
            call: "c".into(),
            tool: tool.into(),
            detail: "x".into(),
            why: String::new(),
            suggest: vec![suggest.into()],
            edits: true,
        });
        t.0.now += 5000;
        let choices = t.0.questions[0].choices("in ~/shop");
        assert_eq!((choices.len(), choices[1].scopes.len()), (3, scopes));
        assert_eq!(choices[1].label, "Yes, and allow all edits");
        assert!(t.0.answer_key('2'));
        let a = t.asks();
        assert_eq!(method(&a), ["session.answer", "session.permissions"]);
        assert_eq!(a[0].1["decision"], "once");
        assert_eq!(a[1].1["mode"], "edits");
    }
}

#[test]
fn a_break_stops_the_turn_first() {
    let mut t = T::new();
    t.on(Event::Busy);
    t.0.interrupt();
    assert_eq!(method(&t.asks()), ["session.abort"]);
    t.0.interrupt();
    let left = |e: &Effect| matches!(e, Effect::Leave(Leaving::Close));
    assert!(t.0.effects().iter().any(left));
}

#[test]
fn escape_goes_from_the_models_back_to_the_kind_they_are_for() {
    let mut t = T::new();
    let kinds = json!({"kinds": [{"name": "side", "kind": "side", "given": true}]});
    let see = Ask::Kinds {
        cwd: String::new(),
        wish: crate::chat::kinds::KindWish::See,
        show: Some("side".into()),
    };
    t.0.answered(see, Ok(kinds));
    let kind = t.labels();
    assert_eq!(kind[0], "Model");
    t.0.choose();
    let list = vec![ModelInfo {
        id: "m1".into(),
        ..ModelInfo::default()
    }];
    let failed = String::new();
    t.on(Event::Models {
        list,
        failed,
        more: false,
    });
    assert!(t.0.menu.as_ref().unwrap().has_model());
    t.0.escape();
    assert_eq!(t.labels(), kind);
}

#[test]
fn commands_in_the_background_say_how_long_they_run() {
    let mut t = T::new();
    let task = |id: &str| TaskInfo {
        id: id.into(),
        command: "make".into(),
        status: "running".into(),
        log: "/log".into(),
        ..TaskInfo::default()
    };
    let list = vec![task("1")];
    t.on(Event::Tasks { list });
    t.0.now += 60_000;
    let list = vec![task("1"), task("2")];
    t.on(Event::Tasks { list });
    t.0.now += 5_000;
    t.say("/tasks");
    let hints = t.0.menu.as_ref().unwrap().shown();
    let hints: Vec<_> = hints.iter().map(|i| i.hint.as_str()).collect();
    assert_eq!(hints, ["1m 05s", "5s"]);
}

#[test]
fn a_question_of_a_turn_that_was_stopped_runs_no_more() {
    let mut t = T::new();
    t.on(Event::ToolStart {
        id: "c".into(),
        tool: "ask".into(),
        args: "Why?".into(),
    });
    t.on(Event::Idle { aborted: true });
    let call = t.0.entries.iter().find_map(|e| e.call()).unwrap();
    assert_eq!(call.state, CallState::Failed);
}

#[test]
fn a_draft_is_back_when_another_window_answers_a_chat() {
    let mut t = T::new();
    t.0.typed("half a thought", 14);
    let ask = Event::Question {
        id: "q".into(),
        text: "Why?".into(),
        choices: Vec::new(),
        fields: Vec::new(),
        server: String::new(),
    };
    t.by("a", ask);
    assert_eq!(t.0.draft, "");
    let text = "So.".into();
    t.by(
        "a",
        Event::Answered {
            id: "q".into(),
            text,
        },
    );
    assert_eq!(t.0.draft, "half a thought");
}

#[test]
fn only_the_output_of_the_last_command_is_copied() {
    let mut t = T::new();
    for (id, output) in [("a", "one\nexit 0"), ("b", "exit 0")] {
        t.on(Event::ToolStart {
            id: id.into(),
            tool: "bash".into(),
            args: "make".into(),
        });
        t.on(Event::ToolEnd {
            id: id.into(),
            ok: true,
            output: output.into(),
            ms: 1,
        });
        t.0.copy_named("output");
        let copied = |e: &Effect| matches!(e, Effect::Copy(t) if t == "one");
        assert_eq!(t.0.effects().iter().any(copied), id == "a");
    }
    assert_eq!(t.0.flashed(), Some("The last command printed nothing."));
}

#[test]
fn names_from_elsewhere_do_what_they_do_there() {
    let mut t = T::new();
    t.say("/clear fix the build");
    t.on(Event::Ready {
        model: "m1".into(),
        effort: String::new(),
        cwd: "/home/me/shop".into(),
        resumed: false,
        mode: AgentMode::Chat,
        permissions: Permissions::Ask,
        lent: Vec::new(),
    });
    let a = t.asks();
    assert_eq!(a.last().unwrap().1["text"], "fix the build");
    t.on(Event::Answer { text: "one".into() });
    t.on(Event::Answer { text: "two".into() });
    t.0.typed("/copy 2", 7);
    t.0.submit(false);
    let copied = |e: &Effect| matches!(e, Effect::Copy(t) if t == "one");
    assert!(t.0.effects().iter().any(copied));
    t.say("/status");
    assert!(t.noted().contains("Folder: ~/shop"), "{}", t.noted());
    let a = t.say("/notifications off");
    assert_eq!(
        (&a[0].1["key"], &a[0].1["value"]),
        (&json!("notify"), &json!("off"))
    );
    // The user's own command of that name is the one that is meant.
    t.on(Event::Idle { aborted: false });
    t.0.folder.commands = vec![Kept {
        name: "notifications".into(),
        ..Kept::default()
    }];
    assert_eq!(method(&t.say("/notifications off")), ["session.run"]);
    let a = t.say("/cd ../other/./x");
    assert_eq!(a.last().unwrap().1["cwd"], "/home/me/other/x");
    assert_eq!(t.0.cwd, "/home/me/other/x");
}

#[test]
fn a_part_of_the_screen_folds_into_its_pill() {
    let mut t = T::new();
    for q in ["one", "two", "three"] {
        t.on(Event::User { text: q.into() });
        t.on(Event::Answer {
            text: format!("to {q}"),
        });
    }
    let pill = |id: &str, place| Event::Pill {
        id: id.into(),
        label: "l".into(),
        before: 9,
        after: 1,
        text: "short".into(),
        n: 1,
        used: Tally::default(),
        place,
    };
    let said = |t: &T| {
        let mut out = Vec::new();
        for e in &t.0.entries {
            let aside = if e.aside.is_some() { "~" } else { "" };
            match &e.body {
                Body::User(t) | Body::Answer(t) => out.push(format!("{aside}{t}")),
                Body::Pill(p) => out.push(format!("[{}]", p.id)),
                Body::Compacted(s) => out.push(format!("{aside}<{}>", s.id)),
                _ => {}
            }
        }
        out.join(", ")
    };
    // All of it stays to be read, and the note stands where the summary does.
    t.on(pill("a", Some((1, 1))));
    assert_eq!(said(&t), "one, to one, ~two, ~to two, <a>, three, to three");
    t.on(Event::User {
        text: "four".into(),
    });
    // It was sent already, and waits for this.
    t.on(pill("b", Some((0, 1))));
    let all = "~one, ~to one, ~two, ~to two, ~<a>, ~three, ~to three, <b>, four";
    assert_eq!(said(&t), all);
    // It is there already.
    t.on(Event::PillRead {
        id: "b".into(),
        events: vec![Event::User { text: "one".into() }],
    });
    assert_eq!(said(&t), all);
    t.on(Event::PillGone { id: "b".into() });
    let was = "one, to one, ~two, ~to two, <a>, three, to three, four";
    assert_eq!(said(&t), was);
}

#[test]
fn what_was_said_before_a_summary_comes_when_the_user_scrolls_up_to_it() {
    let mut t = T::new();
    let pill = |id: &str| Event::Pill {
        id: id.into(),
        label: "l".into(),
        before: 9,
        after: 1,
        text: "short".into(),
        n: 1,
        used: Tally {
            requests: 1,
            nano: 1_230_000_000,
            ..Tally::default()
        },
        place: None,
    };
    let user = |t: &str| Event::User { text: t.into() };
    t.on(pill("b"));
    t.on(user("three"));
    t.asks();
    let is_line = |e: &Entry| matches!(e.body, Body::Pill(_));
    let note = |t: &T| {
        let e = { t.0.entries.iter() }.rfind(|e| matches!(e.body, Body::Compacted(_)));
        t.0.cost(e.unwrap())
    };
    assert_eq!(note(&t).as_deref(), Some("1.23 credits"));
    let end = t.0.entries.len();
    // Only once it is in view, and only once.
    t.0.scrolls_up(end - 1..end);
    assert!(t.asks().is_empty());
    t.0.scrolls_up(0..end);
    t.0.scrolls_up(0..end);
    let asks = t.asks();
    assert_eq!(method(&asks), ["session.read_pill"]);
    assert_eq!(asks[0].1["id"], "b");
    t.on(Event::PillRead {
        id: "b".into(),
        events: vec![pill("a"), user("two")],
    });
    // What was put aside before that waits for the same in turn.
    let all = &t.0.entries;
    assert_eq!(all.iter().filter(|e| is_line(e)).count(), 1);
    assert_eq!(all.iter().filter(|e| e.aside.is_some()).count(), 3);
    t.0.scrolls_up(0..end);
    assert_eq!(t.asks()[0].1["id"], "a");
}

#[test]
fn a_checkpoint_shows_to_who_asked_for_it() {
    let mut t = T::new();
    let one = |n: u64| Checkpoint {
        n,
        label: format!("asked {n}"),
        text: format!("<overview>\nSo far {n}.\n</overview>"),
        before: 9,
    };
    let list = || Event::Checkpoints {
        list: vec![one(1), one(2)],
    };
    // Another window asked.
    t.on(list());
    assert!(t.0.menu.is_none() && t.0.entries.len() == 1);
    assert_eq!(
        method(&t.say("/session checkpoints")),
        ["session.checkpoints"]
    );
    t.on(list());
    let menu = t.0.menu.take().unwrap();
    assert_eq!(menu.chosen().unwrap().label, "2. asked 2");
    t.say("/session checkpoints 1");
    t.on(list());
    let e = t.0.entries.last().unwrap();
    let Body::Summary { head, text } = &e.body else {
        panic!("{e:?}")
    };
    assert_eq!(head, "Checkpoint 1 · asked 1");
    assert_eq!(text, "### Overview\n\nSo far 1.");
    assert_eq!(e.open, Some(true));
    // Escape closes it, as anything else that was opened.
    let last = t.0.entries.len() - 1;
    assert!(t.0.to_fold(0..last + 1, None).is_some());
    t.say("/session checkpoints 7");
    t.on(list());
    let e = t.0.entries.last().unwrap();
    assert_eq!(
        e.body,
        Body::Error("There is no checkpoint 7. This session has 2 checkpoints.".into())
    );
    t.say("/session checkpoints");
    t.on(Event::Checkpoints { list: Vec::new() });
    assert!(t.noted().contains("no checkpoints yet"), "{}", t.noted());
    assert_eq!(method(&t.say("/session")), ["session.checkpoints"]);
    // With other words it looks for a session, as it always did.
    assert_eq!(t.say("/session coupon")[0].0, t.say("/resume coupon")[0].0);
}

#[test]
fn a_search_gives_back_what_was_being_written() {
    let mut t = T::new();
    t.0.typed("half a thought", 14);
    t.0.find("");
    assert_eq!(t.0.draft(), "/find ");
    t.0.escape();
    assert_eq!(t.0.draft(), "half a thought");
    t.0.find("");
    t.0.find("");
    t.0.typed("/find zebra", 11);
    t.0.submit(false);
    assert_eq!(t.0.draft(), "half a thought");
    // Without one it is over with one key.
    t.0.typed("", 0);
    t.0.sought = None;
    t.0.find("");
    t.0.escape();
    assert_eq!(t.0.draft(), "");
}

#[test]
fn a_thought_after_an_answer_began_doesnt_double_it() {
    let piece = |s: &str| Event::Delta { text: s.into() };
    let hm = || Event::Thinking { text: "hm".into() };
    let whole = |s: &str| Event::Answer { text: s.into() };
    let shows = |events: Vec<Event>| {
        let mut t = T::new();
        t.on(Event::User { text: "go".into() });
        t.on(Event::Busy);
        events.into_iter().for_each(|e| t.on(e));
        let mut said = Vec::new();
        for e in &t.0.entries {
            if let Body::Answer(s) | Body::Thinking(s) = &e.body {
                said.push(s.clone());
            }
        }
        said
    };
    let one = [
        piece("I'll "),
        piece("fix it."),
        hm(),
        whole("I'll fix it."),
    ];
    assert_eq!(shows(one.to_vec()), ["I'll fix it.", "hm"]);
    let two = [piece("One."), hm(), piece("Tw"), whole("One.\n\nTwo.")];
    assert_eq!(shows(two.to_vec()), ["One.", "hm", "Two."]);
    let other = [piece("One."), hm(), piece("Tw"), whole("Else.")];
    assert_eq!(shows(other.to_vec()), ["hm", "Else."]);
    let next = [whole("One."), hm(), whole("One.")];
    assert_eq!(shows(next.to_vec()), ["One.", "hm", "One."]);
    let anew = [piece("On"), hm(), piece("e"), Event::Again, whole("One.")];
    assert_eq!(shows(anew.to_vec()), ["hm", "One."]);
}

#[test]
fn what_is_said_during_an_answer_stands_behind_it() {
    let mut t = T::new();
    let piece = |s: &str| Event::Delta { text: s.into() };
    let user = |s: &str| Event::User { text: s.into() };
    t.on(user("one"));
    t.on(Event::Busy);
    t.on(Event::Thinking { text: "hm".into() });
    t.on(user("and"));
    t.on(piece("The fir"));
    t.on(user("wait"));
    t.on(Event::Note { text: "n".into() });
    t.on(piece("st is"));
    t.on(Event::Answer {
        text: "The first is done.".into(),
    });
    t.on(piece("Now"));
    t.on(Event::Answer {
        text: "Now that.".into(),
    });
    let said: Vec<_> = t
        .0
        .entries
        .iter()
        .filter_map(|e| match &e.body {
            Body::User(s) | Body::Answer(s) | Body::Thinking(s) | Body::Note(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        said,
        [
            "one",
            "hm",
            "The first is done.",
            "and",
            "wait",
            "n",
            "Now that."
        ]
    );
    assert!(t.0.entries.iter().all(|e| !e.live));
}

#[test]
fn what_a_turn_took_is_at_its_end() {
    let mut t = T::new();
    let spent = |turn: &str, requests, nano| Event::Spent {
        turn: turn.into(),
        used: Tally {
            requests,
            nano,
            input: 1_000,
            output: 20,
            ..Tally::default()
        },
    };
    let say = |text: &str| Event::Answer { text: text.into() };
    let costs = |t: &T| -> Vec<(String, u64)> {
        let of = |e: &Entry| match (&e.body, e.cost) {
            (Body::Answer(a), Some(c)) => Some((a.clone(), c.nano)),
            (_, Some(c)) => Some(("another".to_owned(), c.nano)),
            _ => None,
        };
        t.0.entries.iter().filter_map(of).collect()
    };
    t.on(Event::User { text: "go".into() });
    // What failed before the model said a word has no place of its own.
    t.on(spent("a", 1, 5));
    assert_eq!(costs(&t), []);
    t.on(say("Half."));
    t.on(spent("a", 1, 5));
    assert_eq!(costs(&t), [("Half.".to_owned(), 5)]);
    // It went on by itself, so its end moved.
    t.on(say("Done."));
    t.on(spent("a", 2, 9));
    assert_eq!(costs(&t), [("Done.".to_owned(), 9)]);
    t.on(Event::User {
        text: "more".into(),
    });
    t.on(say("More."));
    t.on(spent("b", 1, 2_000_000_000));
    let want = [("Done.".to_owned(), 9), ("More.".to_owned(), 2_000_000_000)];
    assert_eq!(costs(&t), want);
    let shown = |t: &T| {
        let last = t.0.entries.last().expect("an entry");
        t.0.cost(last)
    };
    assert_eq!(shown(&t).as_deref(), Some("2.00 credits"));
    let v = json!({"path": "/c", "settings": [setting("show_credits", "false")]});
    t.0.answered(Ask::Settings { show: false }, Ok(v));
    assert_eq!(shown(&t), None);
}

#[test]
fn a_word_after_allow_is_a_mode_and_the_rest_a_command() {
    let mut t = T::new();
    for (word, mode) in [
        ("/allow all", "all"),
        ("/allow auto", "auto"),
        ("/allow edits", "edits"),
        ("/allow off", "ask"),
        ("/permissions never", "never"),
        ("/yolo", "all"),
        ("/allow-all", "all"),
        ("/yolo off", "ask"),
    ] {
        t.0.permissions = if mode == "ask" {
            Permissions::All
        } else {
            Permissions::Ask
        };
        let a = t.say(word);
        assert_eq!(method(&a), ["session.permissions"], "{word}");
        assert_eq!(a[0].1["mode"], mode, "{word}");
        assert!(t.0.menu.is_none());
    }
    for (line, rule, keep) in [
        ("/allow npm test", "bash(npm test:*)", "session"),
        ("/allow make", "bash(make:*)", "session"),
        ("/allow bash(npm test)", "bash(npm test)", "session"),
        ("/allow project git push *", "bash(git push:*)", "project"),
        ("/allow edit", "edit", "session"),
        ("/allow project edits", "edits", "project"),
        ("/deny Bash", "bash", "session"),
        ("/allow tool deploy", "deploy", "session"),
        ("/allow scripts/test", "bash(scripts/test:*)", "session"),
        ("/deny \"rm -rf\"", "bash(rm -rf:*)", "session"),
        ("/deny npm run 'a b'", "bash(npm run a b:*)", "session"),
        (
            "/allow grep 'a|b' \"it's\"",
            "bash(grep a|b it's:*)",
            "session",
        ),
    ] {
        let a = t.say(line);
        assert_eq!(method(&a), ["session.rule"], "{line}: no list comes up");
        assert_eq!(
            (&a[0].1["rule"], &a[0].1["keep"]),
            (&json!(rule), &json!(keep))
        );
    }
    // The name of a server is that, and not a command.
    t.on(Event::Mcp {
        list: vec![McpServer {
            name: "db".into(),
            ..McpServer::default()
        }],
        off: false,
    });
    for (line, rule) in [
        ("/deny db", "db/*"),
        ("/deny db/drop", "db/drop"),
        ("/deny db *", "bash(db:*)"),
        ("/deny dbs", "bash(dbs:*)"),
    ] {
        assert_eq!(t.say(line)[0].1["rule"], rule, "{line}");
    }
    // None of these would ever fit a command.
    for line in [
        "/allow a && b",
        "/deny echo $(x)",
        "/ask \"a",
        "/allow X=1 make",
        "/allow tool",
        "/allow *",
        "/allow everywhere :*",
        "/allow project",
    ] {
        assert!(t.say(line).is_empty(), "{line}");
    }
    t.say("/allow");
    t.on(Event::Rules {
        list: vec![Rule {
            verdict: Verdict::Allow,
            rule: "bash(git push:*)".into(),
            keep: Keep::Session,
            from: String::new(),
        }],
    });
    assert_eq!(t.labels().len(), 6);
    assert_eq!(t.labels()[5], "Exceptions");
    t.0.pick(Pick::Rules);
    assert_eq!(t.labels(), ["Always run git push \u{2026}"]);
}

#[test]
fn the_list_of_commands_begins_at_the_best() {
    let mut t = T::new();
    let typed = |t: &mut T, text: &str| {
        t.0.typed(text, text.len());
        t.0.menu.clone()
    };
    typed(&mut t, "/");
    for _ in 0..3 {
        t.0.menu.as_mut().unwrap().step(false);
    }
    let m = typed(&mut t, "/mo").unwrap();
    assert_eq!(m.chosen().unwrap().label, "/model");
    let m = typed(&mut t, "/clear").unwrap();
    assert_eq!(m.at, 0);
    let m = typed(&mut t, "/zzz").unwrap();
    assert_eq!((m.shown().len(), m.about.len()), (0, 1));
    assert!(typed(&mut t, "/usr/bin/env is where?").is_none());
    // What can follow is offered in turn.
    typed(&mut t, "/allow");
    t.0.complete();
    assert_eq!(t.0.draft(), "/allow ");
    assert!(t.0.takes().starts_with("[all|"));
    let m = typed(&mut t, "/allow al").unwrap();
    assert_eq!(m.shown().len(), 1);
    t.asks();
    t.0.choose();
    assert_eq!(t.asks()[0].1["mode"], "all");
    // One that needs words is written out.
    t.0.pick(Pick::Command("rename".into()));
    assert_eq!(t.0.draft(), "/rename ");
}

#[test]
fn a_name_is_changed_where_it_is_and_a_long_one_leaves_room() {
    let mut t = T::new();
    t.0.title = "The parser".into();
    t.say("/rename");
    assert_eq!(t.0.draft(), "/rename The parser");
    assert!(
        t.0.entries
            .iter()
            .all(|e| !matches!(e.body, Body::Error(_)))
    );
    // What deleting means has to be read beside any title.
    let long = format!("\"{}\"", "long ".repeat(20));
    t.0.offer_delete("s1".into(), &long, &cheaphand_protocol::Losses::default());
    let title = &t.0.menu.as_ref().unwrap().title;
    assert!(title.ends_with("? Nothing brings it back."), "{title}");
    assert!(title.chars().count() < 80, "{title}");
}

#[test]
fn a_command_of_the_users_own_can_be_stopped() {
    let begin = || Event::ToolStart {
        id: "own-1".into(),
        tool: "!".into(),
        args: "make watch".into(),
    };
    let end = || Event::ToolEnd {
        id: "own-1".into(),
        ok: false,
        output: "stopped by the user".into(),
        ms: 9,
    };
    let mut t = T::new();
    t.on(begin());
    t.0.escape();
    assert_eq!(method(&t.asks()), ["session.abort"]);
    t.on(end());
    t.0.escape();
    assert!(t.asks().is_empty());
    let mut t = T::new();
    t.on(begin());
    t.0.interrupt();
    assert_eq!(method(&t.asks()), ["session.abort"]);
}

#[test]
fn what_is_missing_shows_in_full() {
    for (runs, shows) in [("cheaphand doctor", Shown::All), ("make", Shown::Some)] {
        let mut t = T::new();
        t.0.entries.clear();
        t.on(Event::ToolStart {
            id: "own-1".into(),
            tool: "!".into(),
            args: runs.into(),
        });
        assert_eq!(t.0.shown(0, false), shows, "{runs}");
    }
}

#[test]
fn a_message_to_the_turn_at_work_waits_until_it_is_read() {
    let mut t = T::new();
    let waits = |t: &T| t.0.entries.iter().filter(|e| e.waits).count();
    let user = |s: &str| Event::User { text: s.into() };
    t.on(user("Fix it"));
    t.on(Event::Busy);
    assert_eq!(waits(&t), 0);
    for s in ["be quick", "and careful"] {
        t.on(user(s));
        t.on(Event::Waits);
    }
    assert_eq!(waits(&t), 2);
    t.on(Event::Heard);
    let left = t.0.entries.iter().find(|e| e.waits).unwrap();
    assert_eq!(left.body, Body::User("and careful".into()));
    t.on(Event::Idle { aborted: true });
    assert_eq!(waits(&t), 0);
}

/// Without the runtime no session opens. It is fetched once the user says so, and then one does.
#[test]
fn the_runtime_is_offered_and_not_just_fetched() {
    let mut c = Chat::new("/w", "/home/me", OpenSession::default());
    let asks = |c: &mut Chat| -> Vec<Ask> {
        let all = c.effects().into_iter();
        all.filter_map(|e| match e {
            Effect::Ask(a) => Some(a),
            _ => None,
        })
        .collect()
    };
    let opens = |all: Vec<Ask>| all.into_iter().find(|a| matches!(a, Ask::Open(_)));
    c.open("s7");
    let open = opens(asks(&mut c)).unwrap();
    let why = format!(
        "{} Run `cheaphand setup` in a terminal.",
        cheaphand_protocol::NO_RUNTIME
    );
    c.answered(open, Err(why));
    let said = |c: &Chat| c.menu.as_ref().map(|m| m.title.clone()).unwrap_or_default();
    assert!(said(&c).contains("isn't here yet"));
    assert!(asks(&mut c).is_empty(), "nothing is fetched yet");
    c.choose();
    let fetch = asks(&mut c).pop().unwrap();
    assert_eq!(fetch.request().0, "runtime.install");
    // It can be tried again.
    c.answered(fetch, Err("No way there.".to_owned()));
    assert!(said(&c).contains("isn't here yet"));
    c.choose();
    let fetch = asks(&mut c).pop().unwrap();
    c.answered(fetch, Ok(json!({})));
    let Some(Ask::Open(o)) = opens(asks(&mut c)) else {
        panic!("no session is opened");
    };
    assert_eq!(o.resume, "s7");
    assert!(c.menu.is_none());
}

/// Those that are set up while it is open come with the next one.
#[test]
fn a_session_without_servers_says_who_gets_them() {
    let mut t = T::new();
    t.0.folder.mcp_servers = vec!["docs".into(), "jira".into()];
    t.say("/mcp");
    t.on(Event::Mcp {
        list: Vec::new(),
        off: false,
    });
    let Some(Body::Note(said)) = t.0.entries.last().map(|e| &e.body) else {
        panic!("nothing is said");
    };
    assert!(
        said.contains("/clear") && said.contains("docs, jira"),
        "{said}"
    );
}

#[test]
fn servers_are_turned_off_one_by_one_and_all_at_once() {
    let mut t = T::new();
    let server = |name: &str, status: &str, off| McpServer {
        name: name.into(),
        status: status.into(),
        off,
        ..McpServer::default()
    };
    let shows = |t: &mut T, list: Vec<McpServer>, off| {
        assert_eq!(method(&t.say("/mcp")), ["session.mcp"]);
        t.on(Event::Mcp { list, off });
    };
    let hints = |t: &T| -> Vec<String> {
        let m = t.0.menu.as_ref().unwrap();
        m.shown().iter().map(|i| i.hint.clone()).collect()
    };
    let list = vec![
        server("db", "connected", false),
        server("kb", "disabled", true),
    ];
    shows(&mut t, list, false);
    assert_eq!(t.labels(), ["db", "kb", "Turn all of them off"]);
    assert_eq!(hints(&t)[..2], ["on", "off"]);
    t.0.pick(Pick::Server("db".into()));
    assert_eq!(t.labels(), ["Turn it off"]);
    assert_eq!(hints(&t), ["in every session, until you turn it on"]);
    let switch = |name: &str, on: bool| {
        let to = json!({"name": name, "on": on, "session": S});
        vec![("session.mcp_switch".to_owned(), to)]
    };
    t.0.pick(Pick::ServerSwitch("db".into(), false));
    assert_eq!(t.asks(), switch("db", false));

    let list = vec![
        server("db", "disabled", false),
        server("kb", "disabled", true),
    ];
    shows(&mut t, list, true);
    assert_eq!(t.labels(), ["db", "kb", "Turn MCP servers on"]);
    assert!(hints(&t)[1].contains("stays off") && hints(&t)[2].contains("one by one"));
    t.0.pick(Pick::Server("db".into()));
    assert_eq!(t.labels(), ["Keep it off when the others come back"]);
    // The switch for all is there though nothing is set up here.
    shows(&mut t, Vec::new(), true);
    assert_eq!(t.labels(), ["Turn MCP servers on"]);

    assert_eq!(t.say("/mcp off all"), switch("", false));
    assert_eq!(t.say("/mcp on kb"), switch("kb", true));
    assert_eq!(method(&t.say("/mcp login kb")), ["session.mcp_login"]);
}

#[test]
fn a_turn_that_runs_already_counts_from_its_beginning() {
    let mut c = Chat::new("/home/me/shop", "/home/me", OpenSession::default());
    c.now = 100_000;
    c.open(S);
    let asked = c.effects().into_iter().find_map(|e| match e {
        Effect::Ask(a @ Ask::Open(_)) => Some(a),
        _ => None,
    });
    let there = json!({"session": S, "joined": true, "past": 4, "works": 61_000});
    c.answered(asked.unwrap(), Ok(there));
    let over = Event::Idle { aborted: false };
    let said = Event::User {
        text: "go on".into(),
    };
    for e in [Event::Busy, over.clone(), said, Event::Busy] {
        c.happened(S, e.into());
    }
    assert_eq!((c.busy, c.since), (true, 39_000));
    c.happened(S, over.into());
    c.happened(S, Event::Busy.into());
    assert_eq!(c.since, 100_000);
}

#[test]
fn the_list_says_what_agents_began() {
    let how = |how: &str| {
        super::ask::origin_of(&SessionEntry {
            from: "s1".into(),
            how: how.into(),
            ago: 3,
            ..SessionEntry::default()
        })
    };
    assert_eq!(how("handed"), "handed off by an agent, just now");
    assert_eq!(how("agent"), "begun by an agent, just now");
    assert_eq!(how("fork"), "fork, just now");
}

#[test]
fn a_session_that_is_gone_owes_no_word_about_what_was_wanted_of_it() {
    let mut t = T::new();
    let all = t.0.entries.len();
    let ask = |on| Ask::Pair {
        session: "s0".into(),
        on,
    };
    t.0.answered(ask(false), Err("The session s0 isn't open.".into()));
    assert_eq!(t.0.entries.len(), all);
    t.0.answered(ask(true), Err("No.".into()));
    assert_eq!(t.0.entries.len(), all + 1);
}

/// Only what is stopped stops. To go somewhere else is none of that, whichever way it is done.
#[test]
fn a_session_that_is_left_goes_on() {
    let talks = || {
        let mut t = T::new();
        t.say("go");
        t.on(Event::User { text: "go".into() });
        t
    };
    type Way = fn(&mut T);
    let ways: [(&str, Way); 4] = [
        ("/sub", |t| {
            t.0.command("sub");
        }),
        ("/cd /tmp", |t| {
            t.0.command("cd /tmp");
        }),
        ("a list", |t| {
            let pick = Pick::Session {
                id: "other".into(),
                cwd: "/w".into(),
                host: String::new(),
            };
            t.0.menu = Some(Menu::new("Go to", vec![Item::new("other", "", pick)]));
            t.0.choose();
        }),
        ("the tree", |t| t.0.open("other")),
    ];
    for (way, go) in ways {
        let mut t = talks();
        t.on(Event::Busy);
        go(&mut t);
        let asks = t.asks();
        let asked = |m: &str| asks.iter().filter(|a| a.0 == m).count();
        assert_eq!(
            (asked("session.close"), asked("session.leave")),
            (0, 1),
            "{way}"
        );
        let says = t.0.flashed().unwrap_or_default();
        assert_eq!(
            says, "The session before goes on. /go - goes back to it.",
            "{way}"
        );
    }
    // The same one is opened anew, so that it takes what changed.
    let mut t = talks();
    t.0.start_over("");
    assert_eq!(t.asks()[0].0, "session.close");
}

#[test]
fn the_page_of_a_kind_says_what_its_tokens_are_for() {
    let mut t = T::new();
    let sizes = json!([
        ["the prompt of profile \"ask\"", 361],
        ["12 skills", 700],
        ["AGENTS.md", 200],
        ["the tool read", 60],
        ["the tool bash", 240]
    ]);
    let kinds = json!({"kinds": [{"name": "ask", "kind": "ask", "given": true,
        "tools": ["read", "bash", "custom", "mcp"], "sizes": sizes}], "tools": [{"name": "kb/*"}]});
    let wish = crate::chat::kinds::KindWish::See;
    let show = Some("ask".into());
    let cwd = String::new();
    t.0.answered(Ask::Kinds { cwd, wish, show }, Ok(kinds.clone()));
    let about = t.0.menu.as_ref().unwrap().about.join(" ");
    let want = "Tokens: 12 skills ~700, prompt ~361, tools ~300, AGENTS.md ~200. The tools of";
    assert!(about.contains(want), "{about}");
    // What it only has room for isn't a tool.
    t.0.answered(
        Ask::Kinds {
            cwd: String::new(),
            wish: crate::chat::kinds::KindWish::See,
            show: Some(String::new()),
        },
        Ok(kinds),
    );
    let line = t.0.menu.as_ref().unwrap().shown()[0].hint.clone();
    assert!(line.contains("  2 tools  "), "{line}");
}

/// Each list that led to another is there again, at the line that was chosen in it.
#[test]
fn escape_goes_back_one_list_and_closes_the_first() {
    let mut t = T::new();
    let one = |name: &str| json!({"name": name, "kind": name, "given": true, "tools": ["bash"]});
    let kinds = json!({"kinds": [one("full"), one("side"), one("ask")],
        "tools": [{"name": "read"}, {"name": "bash"}]});
    let see = |show: &str| Ask::Kinds {
        cwd: String::new(),
        wish: crate::chat::kinds::KindWish::See,
        show: Some(show.into()),
    };
    let menu = |t: &T| {
        let m = t.0.menu.as_ref().expect("a list");
        let says = m.keys().last().unwrap().1;
        (m.title.clone(), m.chosen().unwrap().label.clone(), says)
    };
    t.0.answered(see(""), Ok(kinds.clone()));
    let pick = |t: &mut T, label: &str| {
        let at = t.labels().iter().position(|l| l.contains(label));
        t.0.menu.as_mut().unwrap().at = at.unwrap_or_else(|| panic!("{label}"));
        t.0.choose();
    };
    let first = menu(&t);
    assert_eq!(first.2, "closes");
    pick(&mut t, "ask");
    assert_eq!(menu(&t).2, "back");
    pick(&mut t, "Tools");
    let tools = menu(&t);
    assert!(tools.0.starts_with("Tools: ") && tools.2 == "back");
    // One that was changed there is no step further.
    pick(&mut t, "read");
    t.0.answered(see("ask"), Ok(kinds.clone()));
    assert!(menu(&t).0.starts_with("Tools: "));
    t.0.escape();
    assert_eq!(menu(&t).1, "Tools");
    t.0.escape();
    let list = menu(&t);
    assert_eq!((list.0, list.2), (first.0, first.2));
    assert!(list.1.contains("ask"));
    t.0.escape();
    assert!(t.0.menu.is_none());
    // What was opened by itself has nothing to go back to.
    t.0.answered(see("ask"), Ok(kinds));
    assert_eq!(menu(&t).2, "closes");
    t.0.escape();
    assert!(t.0.menu.is_none());
}

#[test]
fn escape_goes_from_a_setting_back_to_all_of_them() {
    let mut t = T::new();
    let all = json!({"path": "/c", "settings": [setting("theme", ""), setting("side_model", "")]});
    t.0.answered(Ask::Settings { show: true }, Ok(all));
    let m = t.0.menu.as_mut().unwrap();
    let side = |i: &&Item| i.pick == Pick::Setting("side_model".into());
    m.at = m.shown().iter().position(side).unwrap();
    t.0.choose();
    let list = vec![ModelInfo {
        id: "m1".into(),
        ..ModelInfo::default()
    }];
    let failed = String::new();
    t.on(Event::Models {
        list,
        failed,
        more: false,
    });
    t.serve();
    assert_eq!(t.0.menu.as_ref().unwrap().keys().last().unwrap().1, "back");
    t.0.escape();
    let m = t.0.menu.as_ref().unwrap();
    assert_eq!(m.chosen().unwrap().pick, Pick::Setting("side_model".into()));
    t.0.escape();
    assert!(t.0.menu.is_none());
}

/// The lists of one session are none of the next one's.
#[test]
fn escape_goes_back_to_nothing_of_another_session() {
    let mut t = T::new();
    let list = |title: &str, pick| Some(Menu::new(title, vec![Item::new("a", "", pick)]));
    let pick = Pick::Session {
        id: "other".into(),
        cwd: "/w".into(),
        host: String::new(),
    };
    t.0.menu = list("Go to", pick);
    t.0.choose();
    t.serve();
    t.0.menu = list("Another", Pick::Nothing);
    t.serve();
    assert!(!t.0.menu.as_ref().unwrap().back);
}

/// The models that couldn't be had are no list to go back to.
#[test]
fn escape_after_trying_again_goes_past_the_failure() {
    let mut t = T::new();
    let list = |id: &str| {
        let ids: Vec<_> = Some(id).filter(|i| !i.is_empty()).into_iter().collect();
        ids.into_iter()
            .map(|id| ModelInfo {
                id: id.into(),
                ..ModelInfo::default()
            })
            .collect::<Vec<_>>()
    };
    t.0.command("model");
    t.on(Event::Models {
        list: list(""),
        failed: "The network is down.".into(),
        more: false,
    });
    t.serve();
    t.0.choose();
    t.on(Event::Models {
        list: list("m1"),
        failed: String::new(),
        more: false,
    });
    t.serve();
    assert!(t.0.menu.is_some());
    t.0.escape();
    assert!(t.0.menu.is_none());
}

/// A sub-agent that couldn't be started says why, also in a session that is read back.
#[test]
fn why_a_sub_agent_wasnt_started_is_told() {
    let mut t = T::new();
    t.on(Event::ToolStart {
        id: "a".into(),
        tool: "agent".into(),
        args: "Look around".into(),
    });
    for end in [
        "nothing was started",
        "[nothing was started, 0 ms; context 1k of 100k tokens]",
    ] {
        t.on(Event::ToolEnd {
            id: "a".into(),
            ok: false,
            output: format!("There are: a, b\nThere is no model \"c\".\n{end}"),
            ms: 0,
        });
        let c = t.0.entries.last().and_then(Entry::call).unwrap();
        let note = c.brief().note;
        assert!(note.starts_with("nothing was started"), "{note}");
        assert!(note.ends_with("There is no model \"c\"."), "{note}");
    }
}
