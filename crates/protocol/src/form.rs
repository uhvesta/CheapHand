//! What is asked in one go: the fields of a question, and what is filled in.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Number;

use crate::event::Choice;

/// What a field takes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    /// Words, or one of its choices.
    #[default]
    Text,
    /// Any number of its choices.
    Several,
    /// One of its two choices, whose values are `true` and `false`.
    YesNo,
    Number,
    /// A number without a fraction.
    Whole,
}

/// One part of a [`crate::Event::Question`], such as one of three questions that are asked at once.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Field {
    /// What its answer goes by.
    pub key: String,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    pub kind: FieldKind,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// Something else than its choices can be written as well.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    /// Nothing can be sent without it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub must: bool,
    /// What it is unless the user says something else.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preset: Vec<String>,
    /// The least and the most that it can be: of a number, of the letters of a text, or of the
    /// choices that are picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub least: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub most: Option<Number>,
    /// Of a text: `email`, `uri`, `date` or `date-time`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub format: String,
}

/// What the user does with a question.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reaction {
    #[default]
    Answer,
    /// They won't say.
    Decline,
    /// They put it away.
    Cancel,
}

impl Reaction {
    pub(crate) fn is_answer(&self) -> bool {
        *self == Self::Answer
    }
}

/// What is filled in: by the key of a field, the values of what was picked, or what was written.
pub type Filled = BTreeMap<String, Vec<String>>;

impl Field {
    /// Whether it is a number that is asked for.
    pub fn is_number(&self) -> bool {
        matches!(self.kind, FieldKind::Number | FieldKind::Whole)
    }

    fn bounds(&self) -> (Option<f64>, Option<f64>) {
        let of = |n: &Option<Number>| n.as_ref().and_then(Number::as_f64);
        (of(&self.least), of(&self.most))
    }

    /// What it takes, in a few words, such as `from 1 to 5`. Empty where that is anything.
    pub fn takes(&self) -> String {
        let what = match (self.kind, self.format.as_str()) {
            (FieldKind::Number, _) => "a number",
            (FieldKind::Whole, _) => "a whole number",
            (FieldKind::Text, "email") => return "an e-mail address".to_owned(),
            (FieldKind::Text, "uri") => return "a link, with https://".to_owned(),
            (FieldKind::Text, "date") => return "a date, such as 2027-03-31".to_owned(),
            (FieldKind::Text, "date-time") => {
                return "a date and a time, such as 2027-03-31T09:00:00Z".to_owned();
            }
            _ => "",
        };
        let range = match (&self.least, &self.most) {
            (Some(a), Some(b)) if a == b => a.to_string(),
            (Some(a), Some(b)) if self.is_number() => format!("from {a} to {b}"),
            (Some(a), Some(b)) => format!("{a} to {b}"),
            (Some(a), None) => format!("at least {a}"),
            (None, Some(b)) => format!("at most {b}"),
            (None, None) => return what.to_owned(),
        };
        match self.kind {
            FieldKind::Text => format!("{range} letters"),
            FieldKind::Several => format!("pick {range}"),
            _ => format!("{what} {range}"),
        }
    }

    /// Whether it can be answered with `values`, and if not, what it takes.
    pub fn check(&self, values: &[String]) -> Result<(), String> {
        let says = |ok: bool| match ok {
            true => Ok(()),
            false => Err(format!("This takes {}.", self.takes())),
        };
        let (least, most) = self.bounds();
        let within = |n: f64| least.is_none_or(|a| n >= a) && most.is_none_or(|b| n <= b);
        if values.is_empty() {
            return match self.must {
                true => Err("This one needs an answer.".to_owned()),
                false => Ok(()),
            };
        }
        let known = |v: &String| self.choices.iter().any(|c| c.is(v));
        if !self.choices.is_empty() && !self.own && !values.iter().all(known) {
            return Err("Pick one of these.".to_owned());
        }
        match self.kind {
            FieldKind::Several => match within(values.len() as f64) {
                true => Ok(()),
                false => Err(format!("Here you can {}.", self.takes())),
            },
            FieldKind::YesNo => Ok(()),
            FieldKind::Number | FieldKind::Whole => {
                let n = values[0].trim().parse::<f64>().ok();
                let whole = |n: &f64| self.kind == FieldKind::Number || n.fract() == 0.0;
                says(
                    n.filter(|n| n.is_finite())
                        .filter(whole)
                        .is_some_and(within),
                )
            }
            FieldKind::Text if self.choices.is_empty() => {
                let v = values[0].as_str();
                let looks = match self.format.as_str() {
                    "email" => v.split_once('@').is_some_and(|(name, at)| {
                        !name.is_empty() && at.contains('.') && !v.contains(char::is_whitespace)
                    }),
                    "uri" => v.split_once("://").is_some_and(|(kind, rest)| {
                        !kind.is_empty() && !rest.is_empty() && !v.contains(char::is_whitespace)
                    }),
                    "date" => is_date(v),
                    "date-time" => v
                        .split_once(['T', 't', ' '])
                        .is_some_and(|(day, time)| is_date(day) && is_time(time)),
                    _ => true,
                };
                says(looks && within(v.chars().count() as f64))
            }
            FieldKind::Text => Ok(()),
        }
    }
}

fn numbers(text: &str, by: char) -> Option<Vec<u32>> {
    let part = |p: &str| p.parse().ok().filter(|_| !p.starts_with('+'));
    text.split(by).map(part).collect()
}

fn is_date(text: &str) -> bool {
    text.len() == 10
        && numbers(text, '-')
            .is_some_and(|n| n.len() == 3 && (1..=12).contains(&n[1]) && (1..=31).contains(&n[2]))
}

/// A time with where it holds, as in `09:00:00Z` or `09:00:00+01:00`.
fn is_time(text: &str) -> bool {
    let (time, offset) = match text.strip_suffix(['Z', 'z']) {
        Some(t) => (t, "00:00"),
        None => match text.rfind(['+', '-']) {
            Some(at) => (&text[..at], &text[at + 1..]),
            None => return false,
        },
    };
    let time = time.split_once('.').map_or(time, |t| t.0);
    let fits = |n: Vec<u32>, len| n.len() == len && n[0] < 24 && n[1..].iter().all(|n| *n < 61);
    numbers(time, ':').is_some_and(|n| fits(n, 3))
        && numbers(offset, ':').is_some_and(|n| fits(n, 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(kind: FieldKind, least: Option<u64>, most: Option<u64>) -> Field {
        Field {
            kind,
            least: least.map(Number::from),
            most: most.map(Number::from),
            ..Field::default()
        }
    }

    fn ok(f: &Field, text: &str) -> bool {
        f.check(&[text.to_owned()]).is_ok()
    }

    #[test]
    fn a_number_is_within_its_bounds() {
        let f = field(FieldKind::Whole, Some(1), Some(5));
        assert_eq!(f.takes(), "a whole number from 1 to 5");
        assert!(ok(&f, "1") && ok(&f, " 5 "));
        assert!(!ok(&f, "0") && !ok(&f, "2.5") && !ok(&f, "two") && !ok(&f, "NaN"));
        assert!(ok(&field(FieldKind::Number, None, None), "-2.5"));
    }

    #[test]
    fn a_text_looks_like_what_it_is() {
        let f = |format: &str| Field {
            format: format.to_owned(),
            ..Field::default()
        };
        assert!(ok(&f("email"), "a@b.org") && !ok(&f("email"), "a@b") && !ok(&f("email"), "me"));
        assert!(ok(&f("uri"), "https://b.org/x") && !ok(&f("uri"), "b.org"));
        assert!(ok(&f("date"), "2027-03-31") && !ok(&f("date"), "31.3.2027"));
        let time = f("date-time");
        assert!(ok(&time, "2027-03-31T09:00:00Z") && ok(&time, "2027-03-31T09:00:00.5+01:00"));
        assert!(!ok(&time, "2027-03-31 09:00"));
        let long = field(FieldKind::Text, Some(2), None);
        assert!(ok(&long, "ab") && !ok(&long, "ä"));
    }

    #[test]
    fn choices_are_picked_by_what_they_say_or_stand_for() {
        let mut f = field(FieldKind::Several, Some(1), Some(2));
        let choice = |label: &str, value: &str| Choice {
            label: label.to_owned(),
            value: value.to_owned(),
            ..Choice::default()
        };
        f.choices = vec![choice("A", "a"), choice("B", ""), choice("C", "")];
        let check =
            |f: &Field, v: &[&str]| f.check(&v.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>());
        assert!(check(&f, &["a", "B"]).is_ok() && check(&f, &["A"]).is_err());
        assert_eq!(
            check(&f, &["a", "B", "C"]).unwrap_err(),
            "Here you can pick 1 to 2."
        );
        assert!(check(&f, &["D"]).is_err());
        f.own = true;
        assert!(check(&f, &["D"]).is_ok() && check(&f, &[]).is_ok());
        f.must = true;
        assert!(check(&f, &[]).is_err());
    }
}
