//! What the model or an MCP server asks the user, one thing or several in one go.

use cheaphand_protocol::{AgentMode, Choice, Event, Field, FieldKind, Filled, Reaction};
use serde_json::{Map, Number, Value, json};

use super::{Core, Fx};
use crate::json::Json;
use crate::text::first_line;

/// What the model is told where the user gives no answer.
const NOBODY: &str = "Nobody is there to answer. Decide it yourself, and say what you assumed.";
const NOTHING: &str = "There is no question in this. Each of questions has a question.";
const DECLINED: &str =
    "The user doesn't want to answer this. Go on without it, and say what you assumed.";
const CANCELLED: &str = "The user cancelled the question.";

/// Something that waits for the user's answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Question {
    pub id: String,
    text: String,
    choices: Vec<Choice>,
    fields: Vec<Field>,
    /// The MCP server that asks. Without one it is the model.
    server: String,
    /// There is nothing to fill in, only a page to open or a yes to give.
    page: bool,
}

impl Question {
    /// Whether this call waits for the answer. An MCP server that asks doesn't say for which.
    pub fn holds(&self, call: &str) -> bool {
        self.id == call || !self.server.is_empty()
    }

    fn event(&self) -> Event {
        Event::Question {
            id: self.id.clone(),
            text: self.text.clone(),
            choices: self.choices.clone(),
            fields: self.fields.clone(),
            server: self.server.clone(),
        }
    }
}

fn choice_of(c: &Value) -> Option<Choice> {
    let c = match c.as_str() {
        Some(label) => Choice {
            label: label.to_owned(),
            ..Choice::default()
        },
        None => Choice {
            label: c.text("label").to_owned(),
            about: c.text("about").to_owned(),
            ..Choice::default()
        },
    };
    Some(c).filter(|c| !c.label.is_empty())
}

/// One of the questions that the model asks at once, the `n`th from 1.
fn part_of(n: usize, q: &Value) -> Field {
    let title = q.text("title").trim();
    let several = q.flag("pickMany");
    let choices: Vec<_> = q.list("choices").iter().filter_map(choice_of).collect();
    Field {
        key: n.to_string(),
        title: if title.is_empty() {
            format!("Question {n}")
        } else {
            first_line(title, 40)
        },
        // One that is only words has no more to it.
        about: q.as_str().unwrap_or(q.text("question")).trim().to_owned(),
        kind: if several && !choices.is_empty() {
            FieldKind::Several
        } else {
            FieldKind::Text
        },
        choices,
        own: true,
        ..Field::default()
    }
}

/// What a call of the tool asks, in a line: what several are about, or else their names.
pub(super) fn asked_in(args: &Value) -> String {
    let all = args.list("questions");
    match (args.text("question").trim(), all) {
        ("", [one]) => part_of(1, one).about,
        ("", all) => {
            let names = all.iter().enumerate();
            let names: Vec<_> = names.map(|(i, q)| part_of(i + 1, q).title).collect();
            names.join(", ")
        }
        (about, _) => about.to_owned(),
    }
}

/// A value as it is written in a field.
fn written(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(_) | Value::Bool(_) => Some(v.to_string()),
        _ => None,
    }
}

/// The choices that a schema has: as `enum` with or without `enumNames`, or each with a `title`.
fn choices_of(s: &Value) -> Vec<Choice> {
    let choice = |value: &Value, label: &str| {
        let value = written(value)?;
        let label = if label.is_empty() { &value } else { label };
        Some(Choice {
            label: label.to_owned(),
            value: if label == value { String::new() } else { value },
            ..Choice::default()
        })
    };
    let names = s.texts("enumNames");
    let named = |(i, v)| choice(v, names.get(i).map_or("", String::as_str));
    let plain = s.list("enum").iter().enumerate().filter_map(named);
    let titled = [s.list("oneOf"), s.list("anyOf")].concat();
    let titled = titled
        .iter()
        .filter_map(|c| choice(c.at("const"), c.text("title")));
    plain.chain(titled).collect()
}

/// The fields of the form that an MCP server wants filled in.
fn fields_of(schema: &Value) -> Vec<Field> {
    let must = schema.texts("required");
    let field = |(key, s): (&String, &Value)| {
        let number = |k: &str| s.at(k).as_number().cloned();
        let (kind, choices, least, most) = match s.text("type") {
            "boolean" => {
                let choice = |label: &str, value: &str| Choice {
                    label: label.to_owned(),
                    value: value.to_owned(),
                    ..Choice::default()
                };
                let both = vec![choice("Yes", "true"), choice("No", "false")];
                (FieldKind::YesNo, both, None, None)
            }
            "array" => {
                let (least, most) = (number("minItems"), number("maxItems"));
                (FieldKind::Several, choices_of(s.at("items")), least, most)
            }
            t @ ("number" | "integer") => {
                let kind = if t == "integer" {
                    FieldKind::Whole
                } else {
                    FieldKind::Number
                };
                (kind, choices_of(s), number("minimum"), number("maximum"))
            }
            _ => {
                let (least, most) = (number("minLength"), number("maxLength"));
                (FieldKind::Text, choices_of(s), least, most)
            }
        };
        let preset = match s.at("default") {
            Value::Array(all) => all.iter().filter_map(written).collect(),
            v => written(v).into_iter().collect(),
        };
        let title = s.text("title").trim();
        Field {
            key: key.clone(),
            title: if title.is_empty() { key } else { title }.to_owned(),
            about: s.text("description").trim().to_owned(),
            kind,
            choices,
            own: false,
            must: must.contains(key),
            preset,
            least,
            most,
            format: s.text("format").to_owned(),
        }
    };
    schema.members("properties").map(field).collect()
}

/// What was given for a field, as its schema has it.
fn value_of(f: &Field, given: &[String]) -> Value {
    let first = given.first().map_or("", |g| g.trim());
    match f.kind {
        FieldKind::Several => json!(given),
        FieldKind::YesNo => json!(first == "true"),
        // It was looked at before that it is one.
        FieldKind::Whole => match first.parse::<f64>() {
            Ok(n) if n.abs() < 9e15 => json!(n as i64),
            _ => Value::Null,
        },
        FieldKind::Number => match first.parse::<Number>() {
            Ok(n) => Value::Number(n),
            Err(_) => json!(first.parse::<f64>().ok()),
        },
        FieldKind::Text => json!(given.first()),
    }
}

/// What the user picked, by what it says there.
fn labels(f: &Field, given: &[String]) -> String {
    let label = |g: &String| {
        let c = f.choices.iter().find(|c| c.given() == g);
        c.map_or_else(|| g.clone(), |c| c.label.clone())
    };
    given.iter().map(label).collect::<Vec<_>>().join(", ")
}

impl Core {
    /// Whether it waits for the user's answer to this.
    pub fn asks_user(&self, id: &str) -> bool {
        self.questions.iter().any(|q| q.id == id)
    }

    fn wait_for(&mut self, q: Question, fx: &mut Fx) {
        fx.events.push(q.event());
        self.questions.push(q);
    }

    /// The model asks.
    pub(super) fn ask_user(&mut self, call: String, args: &Value, fx: &mut Fx) {
        if self.mode == AgentMode::Autopilot {
            fx.results.push((call, NOBODY.to_owned(), true));
            return;
        }
        let mut q = Question {
            id: call,
            text: args.text("question").trim().to_owned(),
            ..Question::default()
        };
        let several = args.list("questions");
        if several.len() > 1 {
            let parts = several.iter().enumerate();
            q.fields = parts.map(|(i, p)| part_of(i + 1, p)).collect();
        } else {
            // One in a list is no other than one by itself.
            let mut f = part_of(1, several.first().unwrap_or(args));
            let about = std::mem::take(&mut f.about);
            if about != q.text {
                q.text = format!("{}\n{about}", q.text).trim().to_owned();
            }
            if f.kind == FieldKind::Several {
                f.title.clear();
                q.fields.push(f);
            } else {
                q.choices = f.choices;
            }
        }
        if q.text.is_empty() && q.fields.iter().all(|f| f.about.is_empty()) {
            fx.results.push((q.id, NOTHING.to_owned(), false));
            return;
        }
        self.wait_for(q, fx);
    }

    /// An MCP server asks.
    pub(super) fn server_asks(&mut self, data: &Value, fx: &mut Fx) {
        let id = data.text("requestId").to_owned();
        let server = match data.text("elicitationSource") {
            "" => "An MCP server",
            name => name,
        };
        let text = data.text("message").to_owned();
        if self.opts.unattended || self.mode == AgentMode::Autopilot {
            fx.note(format!(
                "{server} asked for something and got no answer, since nobody is there: {}",
                first_line(&text, 200)
            ));
            return fx.filled.push((id, Reaction::Cancel, None));
        }
        let url = data.text("url");
        let mut fields = match url {
            "" => fields_of(data.at("requestedSchema")),
            _ => Vec::new(),
        };
        let page = fields.is_empty();
        if page {
            let label = match url {
                "" => "Go on",
                _ => "Go on, I did what the page asks for",
            };
            fields.push(Field {
                key: "page".to_owned(),
                about: url.to_owned(),
                choices: choice_of(&json!(label)).into_iter().collect(),
                must: true,
                ..Field::default()
            });
        }
        let q = Question {
            id,
            text,
            fields,
            server: server.to_owned(),
            page,
            ..Question::default()
        };
        self.wait_for(q, fx);
    }

    /// The server doesn't wait any more, or its question was answered.
    pub(super) fn server_asked(&mut self, id: &str, fx: &mut Fx) {
        if let Some(at) = self.questions.iter().position(|q| q.id == id) {
            self.questions.remove(at);
            fx.events.push(Event::Answered {
                id: id.to_owned(),
                text: String::new(),
            });
        }
    }

    pub(super) fn reply_to_question(
        &mut self,
        id: &str,
        text: &str,
        mut filled: Filled,
        how: Reaction,
        fx: &mut Fx,
    ) {
        let Some(at) = self.questions.iter().position(|q| q.id == id) else {
            return;
        };
        let q = self.questions.remove(at);
        self.guest = false;
        // One that is answered in words alone, from where its fields don't show.
        if let ([f], true, false) = (&q.fields[..], filled.is_empty(), text.is_empty()) {
            let c = f.choices.iter().find(|c| c.label == text);
            let given = c.map_or(text, Choice::given).to_owned();
            filled.insert(f.key.clone(), vec![given]);
        }
        let from_model = q.server.is_empty();
        if how == Reaction::Answer && !from_model {
            let none = Vec::new();
            let wrong = q.fields.iter().find_map(|f| {
                let given = filled.get(&f.key).unwrap_or(&none);
                Some((f, f.check(given).err()?))
            });
            if let Some((f, why)) = wrong {
                // It has to fit, or the server would get nothing at all.
                let name = if f.title.is_empty() {
                    &q.text
                } else {
                    &f.title
                };
                fx.note(format!("{name}: {why}"));
                return self.wait_for(q, fx);
            }
        }
        let said: Vec<_> = q
            .fields
            .iter()
            .map(|f| (f, filled.get(&f.key).filter(|g| !g.is_empty())))
            .collect();
        let shown = match how {
            Reaction::Decline => "declined".to_owned(),
            Reaction::Cancel => "cancelled".to_owned(),
            Reaction::Answer if !text.is_empty() => text.to_owned(),
            Reaction::Answer => {
                let given = said.iter().filter_map(|(f, g)| Some(labels(f, (*g)?)));
                given.collect::<Vec<_>>().join(", ")
            }
        };
        fx.events.push(Event::Answered {
            id: id.to_owned(),
            text: shown,
        });
        if !from_model {
            let content = (how == Reaction::Answer && !q.page).then(|| {
                let given = said
                    .iter()
                    .filter_map(|(f, g)| Some((f.key.clone(), value_of(f, (*g)?))));
                Value::Object(given.collect::<Map<_, _>>())
            });
            return fx.filled.push((id.to_owned(), how, content));
        }
        let told = match how {
            Reaction::Decline => DECLINED.to_owned(),
            Reaction::Cancel => CANCELLED.to_owned(),
            Reaction::Answer if said.len() > 1 && !filled.is_empty() => {
                let line = |(f, g): &(&Field, Option<&Vec<String>>)| {
                    let given = g.map_or_else(|| "no answer".to_owned(), |g| labels(f, g));
                    format!("{}: {}", f.title, self.put_down(&given))
                };
                let lines: Vec<_> = said.iter().map(line).collect();
                format!("The user answered:\n{}", lines.join("\n"))
            }
            Reaction::Answer => {
                let given = match said.first() {
                    Some((f, Some(g))) => labels(f, g),
                    _ => text.to_owned(),
                };
                if given.trim().is_empty() {
                    "The user gave no answer.".to_owned()
                } else {
                    format!("The user answered: {}", self.put_down(&given))
                }
            }
        };
        fx.results.push((id.to_owned(), told, true));
    }
}
