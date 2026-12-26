//! `cheaphand intents`.

use cheaphand_client::{Place, join};
use cheaphand_view::intents::{Row, Tree};
use serde_json::json;

use crate::server::program;
use crate::{Here, Stop, say};

fn line(r: &Row) -> String {
    let says = [r.mark.word(), r.says.as_str()];
    let says: Vec<_> = says.into_iter().filter(|s| !s.is_empty()).collect();
    let says = match says.as_slice() {
        [] => String::new(),
        all => format!("  ({})", all.join(": ")),
    };
    format!("{}{}{says}", "  ".repeat(r.deep), r.title)
}

/// Prints the tree as the server has it.
pub(crate) async fn print(h: &Here, json: bool) -> Result<(), Stop> {
    let here = Place::Here {
        home: h.config.home.clone(),
        program: program(),
    };
    let (client, _events) = join(&here, None, false, None).await?;
    let got = client.call("intents.get", json!({})).await?;
    if json {
        println!("{got:#}");
        return Ok(());
    }
    let mut t = Tree::default();
    t.take(serde_json::from_value(got)?);
    if !t.is_used() {
        say("No session has an intent yet. /intents in one makes such a session.");
        return Ok(());
    }
    for r in t.rows() {
        println!("{}", line(&r));
    }
    say(t.sum());
    if !t.all.paused.is_empty() {
        say(format!("Paused: {}", t.all.paused));
    }
    Ok(())
}
