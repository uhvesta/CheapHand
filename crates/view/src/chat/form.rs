//! What is filled in of a question that the model or an MCP server asks: one thing with its
//! choices, or several, each on a page of its own.

use cheaphand_protocol::{Choice as Offer, Command, Field, FieldKind, Filled, Reaction};

use super::Chat;
use super::questions::Subject;

/// What was done on one page so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Part {
    /// The line that is chosen.
    row: usize,
    picked: Vec<usize>,
    /// What is written in place of a choice, or beside them where several can be picked.
    own: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Form {
    pub fields: Vec<Field>,
    /// The one in view.
    pub at: usize,
    parts: Vec<Part>,
    /// It is a question and its answer, and no more.
    plain: bool,
    /// The user came to the end and was sent back to what has no answer.
    returned: bool,
    /// What is wrong with the answer, or missing.
    pub wrong: String,
}

impl Form {
    pub(super) fn of(choices: Vec<Offer>, fields: Vec<Field>) -> Self {
        let plain = fields.is_empty();
        let fields = match plain {
            true => vec![Field {
                choices,
                own: true,
                ..Field::default()
            }],
            false => fields,
        };
        let parts = fields.iter().map(Part::of).collect();
        Self {
            fields,
            parts,
            plain,
            ..Self::default()
        }
    }

    pub fn field(&self) -> &Field {
        &self.fields[self.at]
    }

    fn part(&mut self) -> &mut Part {
        &mut self.parts[self.at]
    }

    /// The names of what is asked, for where nothing says what all of it is about.
    pub fn names(&self) -> String {
        let all: Vec<_> = self.fields.iter().map(|f| f.title.as_str()).collect();
        all.join(", ")
    }

    /// Whether there is something to go to with Tab.
    pub fn has_pages(&self) -> bool {
        self.fields.len() > 1
    }

    /// The names of the pages, and whether each has an answer.
    pub fn pages(&self) -> impl Iterator<Item = (&str, bool)> {
        let all = self.fields.iter().enumerate();
        all.map(|(i, f)| (f.title.as_str(), self.is_answered(i)))
    }

    /// Whether what is asked now has an answer.
    pub fn has_answer(&self) -> bool {
        self.is_answered(self.at)
    }

    fn is_answered(&self, at: usize) -> bool {
        !self.parts[at].picked.is_empty() || self.own_words(at).is_some()
    }

    /// What is written there, if it is the answer: beside one choice that can be picked it is only
    /// while its line is the chosen one.
    fn own_words(&self, at: usize) -> Option<&str> {
        let (f, p) = (&self.fields[at], &self.parts[at]);
        let counts = f.kind == FieldKind::Several || p.row == f.choices.len();
        Some(p.own.trim()).filter(|o| counts && !o.is_empty())
    }

    /// Whether what is written is the answer, or a part of it.
    pub(super) fn has_words(&self) -> bool {
        self.own_words(self.at).is_some()
    }

    fn values(&self, at: usize) -> Vec<String> {
        let (f, p) = (&self.fields[at], &self.parts[at]);
        let picked = p.picked.iter().map(|i| f.choices[*i].given().to_owned());
        picked
            .chain(self.own_words(at).map(str::to_owned))
            .collect()
    }

    pub(super) fn is_picked(&self, choice: usize) -> bool {
        self.parts[self.at].picked.contains(&choice)
    }

    /// Whether something can be written on this page.
    pub(super) fn takes_words(&self) -> bool {
        let f = self.field();
        f.own || f.choices.is_empty()
    }

    /// The line where that is done, which is the last.
    pub(super) fn words_at(&self) -> Option<usize> {
        self.takes_words().then(|| self.field().choices.len())
    }

    fn tick(&mut self, choice: usize) {
        let p = self.part();
        match p.picked.iter().position(|c| *c == choice) {
            Some(at) => drop(p.picked.remove(at)),
            None => {
                p.picked.push(choice);
                p.picked.sort_unstable();
            }
        }
    }

    /// Where Enter goes on from here, or nowhere once all is said.
    fn next(&mut self) -> Option<usize> {
        let (at, n) = (self.at, self.fields.len());
        let open = |i: &usize| !self.is_answered(*i);
        let after = match self.returned {
            false => Some(at + 1).filter(|i| *i < n),
            true => (at + 1..n).find(open),
        };
        if after.is_some() {
            return after;
        }
        let must = (0..n).find(|i| open(i) && self.fields[*i].must);
        let missing = match self.returned {
            false => must.or_else(|| (0..at).find(open)),
            true => must,
        };
        self.returned |= missing.is_some();
        missing
    }

    fn filled(&self) -> Filled {
        let all = self.fields.iter().enumerate();
        let all = all.map(|(i, f)| (f.key.clone(), self.values(i)));
        all.filter(|(_, v)| !v.is_empty()).collect()
    }
}

impl Part {
    fn of(f: &Field) -> Self {
        let at = |v: &String| f.choices.iter().position(|c| c.given() == v);
        let picked: Vec<_> = f.preset.iter().filter_map(at).collect();
        let own = f.preset.iter().find(|v| at(v).is_none());
        let own = own.filter(|_| f.own || f.choices.is_empty());
        Self {
            row: match (picked.first(), own) {
                (Some(at), _) => *at,
                (None, Some(_)) => f.choices.len(),
                (None, None) => 0,
            },
            own: own.cloned().unwrap_or_default(),
            picked,
        }
    }
}

impl Chat {
    /// What is filled in of the question in view, unless that is about a tool.
    pub fn form(&self) -> Option<&Form> {
        match &self.questions.first()?.subject {
            Subject::Question { form, .. } => Some(form),
            Subject::Permission { .. } => None,
        }
    }

    pub(super) fn form_mut(&mut self) -> Option<&mut Form> {
        match &mut self.questions.first_mut()?.subject {
            Subject::Question { form, .. } => Some(form),
            Subject::Permission { .. } => None,
        }
    }

    /// Keeps how the page in view stands.
    pub(super) fn keep_page(&mut self) {
        // A command that is typed is none of it.
        let words = self.amends && !self.commands();
        let (row, words) = (self.answer_at, words.then(|| self.draft.clone()));
        if let Some(f) = self.form_mut() {
            let p = f.part();
            p.row = row;
            if let Some(words) = words {
                p.own = words;
            }
        }
    }

    /// Shows a page as it was left.
    pub(super) fn show_page(&mut self) {
        let Some(f) = self.form() else {
            return;
        };
        let p = f.parts[f.at].clone();
        self.amends = f.words_at() == Some(p.row);
        self.answer_at = p.row;
        let words = if self.amends { p.own } else { String::new() };
        if self.draft != words {
            self.write(&words);
        }
    }

    /// Goes to another line of the page.
    pub(super) fn stand_on(&mut self, row: usize) {
        self.keep_page();
        if let Some(f) = self.form_mut() {
            f.part().row = row;
            f.wrong.clear();
        }
        self.show_page();
    }

    /// Goes to the page `to`.
    pub fn go_to_page(&mut self, to: usize) {
        self.keep_page();
        if let Some(f) = self.form_mut().filter(|f| to < f.fields.len()) {
            f.at = to;
            f.wrong.clear();
        }
        self.show_page();
    }

    /// Goes to the next page, or the one before. `false` where there is one alone.
    pub fn turn_page(&mut self, back: bool) -> bool {
        let Some(f) = self.form().filter(|f| f.has_pages()) else {
            return false;
        };
        let n = f.fields.len();
        self.go_to_page((f.at + if back { n - 1 } else { 1 }) % n);
        true
    }

    /// One more or one less, where a number is written. `false` where none is.
    pub(super) fn count_on(&mut self, up: bool) -> bool {
        let Some(f) = self.form().map(Form::field) else {
            return false;
        };
        if !f.is_number() || !f.choices.is_empty() {
            return false;
        }
        let bound =
            |n: &Option<serde_json::Number>| n.as_ref().and_then(serde_json::Number::as_f64);
        let (least, most) = (bound(&f.least), bound(&f.most));
        let n = match self.draft.trim().parse::<f64>() {
            Ok(n) if up => n + 1.0,
            Ok(n) => n - 1.0,
            // It begins at an end.
            Err(_) => match (up, least, most) {
                (true, Some(n), _) | (false, _, Some(n)) | (false, Some(n), _) => n,
                _ => 0.0,
            },
        };
        let n = least.map_or(n, |l| n.max(l));
        let n = most.map_or(n, |m| n.min(m));
        self.write(&n.to_string());
        self.keep_page();
        true
    }

    /// Whether the chosen line is one that can be ticked.
    pub fn ticks(&self) -> bool {
        let f = self.form().map(Form::field);
        f.is_some_and(|f| f.kind == FieldKind::Several && self.answer_at < f.choices.len())
    }

    /// Ticks the chosen line, or takes the tick away. `false` where several can't be picked.
    pub fn tick_answer(&mut self) -> bool {
        let at = self.answer_at;
        if !self.takes_answers() || !self.ticks() {
            return false;
        }
        if let Some(f) = self.form_mut() {
            f.tick(at);
            f.wrong.clear();
        }
        true
    }

    /// Takes the answer at `row` of the page in view, and goes on to the next. One that is only
    /// pointed at among several is ticked, which Enter doesn't do.
    pub(super) fn fill_in(&mut self, row: usize, enter: bool) {
        self.keep_page();
        let Some(f) = self.form_mut() else {
            return;
        };
        let several = f.field().kind == FieldKind::Several;
        let own = f.words_at() == Some(row);
        if own && !enter {
            return self.stand_on(row);
        }
        if several && !enter {
            f.tick(row);
            return self.stand_on(row);
        }
        let p = f.part();
        if several {
            // With nothing ticked it is the line that Enter is pressed on.
            if !own && p.picked.is_empty() {
                p.picked.push(row);
            }
        } else if own {
            p.picked.clear();
            if p.own.trim().is_empty() && p.row != row {
                return self.stand_on(row);
            }
        } else {
            p.picked = vec![row];
            p.own.clear();
        }
        p.row = row;
        let at = f.at;
        if own && !f.is_answered(at) && !f.field().choices.is_empty() {
            f.wrong = "Type your answer first.".to_owned();
            return self.show_page();
        }
        let values = self.whole_of(at);
        let Some(f) = self.form_mut() else {
            return;
        };
        if let Err(why) = f.field().check(&values) {
            f.wrong = why;
            return self.show_page();
        }
        let before = f.at;
        if let Some(next) = f.next() {
            f.at = next;
            f.wrong = match (next <= before, f.field().must) {
                (false, _) => String::new(),
                (true, true) => "This one needs an answer.".to_owned(),
                (true, false) => {
                    "No answer here yet. Enter on the last one sends the rest without it."
                        .to_owned()
                }
            };
            return self.show_page();
        }
        self.send_form();
    }

    /// The answers of a page, with what was pasted in full.
    fn whole_of(&self, at: usize) -> Vec<String> {
        let values = self.form().map(|f| f.values(at)).unwrap_or_default();
        values.iter().map(|v| self.pastes.whole(v)).collect()
    }

    fn send_form(&mut self) {
        let Some(f) = self.form() else {
            return;
        };
        let mut filled = f.filled();
        for v in filled.values_mut().flatten() {
            *v = self.pastes.whole(v);
        }
        let text = match f.plain {
            true => std::mem::take(&mut filled).into_values().flatten().next(),
            false => None,
        };
        self.settle_form(text.unwrap_or_default(), filled, Reaction::Answer);
    }

    fn settle_form(&mut self, text: String, filled: Filled, how: Reaction) {
        let Some(id) = self.questions.first().map(|q| q.id.clone()) else {
            return;
        };
        self.take_question(&id);
        self.tell(Command::Reply {
            id,
            text,
            filled,
            how,
        });
    }

    /// Gives no answer to the question in view, and says so. `false` where none is asked, or only
    /// just.
    pub fn decline(&mut self) -> bool {
        self.no_answer(Reaction::Decline)
    }

    /// Puts the question away without a word on it.
    pub(super) fn cancel_question(&mut self) -> bool {
        self.no_answer(Reaction::Cancel)
    }

    fn no_answer(&mut self, how: Reaction) -> bool {
        let asks = self.form().is_some() && self.answers_now() && self.takes_answers();
        if asks {
            self.settle_form(String::new(), Filled::new(), how);
        }
        asks
    }
}
