//! `cheaphand intents`.

use std::path::Path;
use std::time::Duration;

use cheaphand_client::{Place, join};
use cheaphand_core::send_tree;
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

/// How long an agent waits for the server to say what came of what it laid out.
const PATIENCE: Duration = Duration::from_secs(10);

/// Lays out what the agent of a session wrote under that. `to` is where the session finds it. Gives
/// what stands there now.
pub(crate) async fn lay(to: &Path, text: &str) -> Result<String, Stop> {
    let name = send_tree(to, text).map_err(Stop::usage)?;
    // It is `sessions/ID/sends` in the folder of the server.
    let up = |n| to.ancestors().nth(n);
    let told = async {
        let session = up(1)?.file_name()?.to_str()?;
        let here = Place::Here {
            home: up(3)?.to_owned(),
            program: program(),
        };
        let (client, _events) = join(&here, None, false, None).await.ok()?;
        Some(
            client
                .call("intents.laid", json!({"session": session, "name": name}))
                .await,
        )
    };
    let told = tokio::time::timeout(PATIENCE, told).await.ok().flatten();
    let told = match told.transpose() {
        Ok(told) => told.unwrap_or_default(),
        Err(e) => return Err(Stop::usage(e.to_string())),
    };
    Ok(match told["told"].as_str() {
        Some(t) if !t.is_empty() => format!("Laid out. {t}"),
        // The session finds it by itself when the command ends.
        _ => "Laid out. What came of it is told to you next.".to_owned(),
    })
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
