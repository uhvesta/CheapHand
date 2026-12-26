//! `cheaphand todo`.

use cheaphand_client::{Place, join};
use cheaphand_view::todo::{Row, Tree};
use serde_json::json;

use crate::server::program;
use crate::{Here, Stop, say};

fn line(r: &Row) -> String {
    let says = match r.says.as_str() {
        "" => String::new(),
        s => format!(": {s}"),
    };
    format!(
        "{}{}  ({}{says})",
        "  ".repeat(r.deep),
        r.title,
        r.mark.word()
    )
}

/// Prints the tree as the server has it.
pub(crate) async fn print(h: &Here, json: bool) -> Result<(), Stop> {
    let here = Place::Here {
        home: h.config.home.clone(),
        program: program(),
    };
    let (client, _events) = join(&here, None, false, None).await?;
    let got = client.call("todo.get", json!({})).await?;
    if json {
        println!("{got:#}");
        return Ok(());
    }
    let mut t = Tree::default();
    t.take(serde_json::from_value(got)?);
    if !t.is_used() {
        say("There is nothing in the todo tree yet. /todo in a session adds an item.");
        return Ok(());
    }
    for r in t.rows() {
        println!("{}", line(&r));
    }
    say(t.sum());
    if !t.todo.paused.is_empty() {
        say(format!("Paused: {}", t.todo.paused));
    }
    Ok(())
}
