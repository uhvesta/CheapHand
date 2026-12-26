//! Gets the Copilot runtime without npm: the same package, from the same place, by its checksum.

use std::fs::{self, File};
use std::io;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha512};
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::config::{Config, Env, make_home};
use crate::runtime::{RUNTIME_VERSION, find_runtime, installed_runtime, platform};

/// The version that `SUMS` are for. A test holds it against `RUNTIME_VERSION`; change it only
/// together with the sums.
#[cfg(test)]
const SUMS_ARE_FOR: &str = "2.0.16";

/// What npm's registry gives as the SHA-512 of each package of `RUNTIME_VERSION`.
const SUMS: [(&str, &str); 4] = [
    (
        "darwin-arm64",
        "u4HI+WyZCZh80S/hYpiTzsBZ0yzkjFEz2vhLcCJIYHVZDcJ8QkMmEFlCFnBT5byGc0VctrPBr9wzc3pGBpv4nQ==",
    ),
    (
        "darwin-x64",
        "yStb+HwFXHv8p9zAQVKC0wd4syI/7MeKbwxqYUeDffP1wTIN95Q7STb7nJoD3YMsqwPKH+tvEpSIr1H2PrDssQ==",
    ),
    (
        "linux-arm64",
        "PziGp6fVYlRs9Ab76Ct8zP41QsIdu6IQK+0CVMKEahCSVMG5zwnGgDIFv5RkvzTiWfkk2w3UjGQ6OZBZ9lufgw==",
    ),
    (
        "linux-x64",
        "GOMrPzcwbcKgehRsRuCJXEU1YnMLvYC2RWq9ZYOFnXg2kur0cAkv2uH8a6jRvnOy9Ot3qXiima+gkloNUDARXw==",
    ),
];

async fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let done = Command::new(program).args(args).status().await;
    match done {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(format!("{program} isn't here")),
        Err(e) => Err(format!("{program}: {e}")),
        Ok(s) if s.success() => Ok(()),
        Ok(s) if program == "curl" && s.code().is_some_and(is_unreached) => {
            Err("npm's registry can't be reached, so check the network".into())
        }
        Ok(s) => Err(format!("{program} stopped with {s}")),
    }
}

/// Whether curl says with `code` that the network, or a proxy, was in the way.
fn is_unreached(code: i32) -> bool {
    matches!(code, 5..=7 | 28 | 52 | 55 | 56)
}

fn is_ours(file: &Path, sum: &str) -> io::Result<bool> {
    let mut h = Sha512::new();
    io::copy(&mut File::open(file)?, &mut h)?;
    Ok(STANDARD.encode(h.finalize()) == sum)
}

/// Installs the runtime in cheaphand's own folder, if there is none yet.
///
/// # Errors
/// If it can't be fetched, or what came isn't what it should be.
pub async fn install_runtime(c: &Config, env: &Env) -> Result<(), String> {
    // Whoever asks meanwhile waits for the same one.
    static ONE: Mutex<()> = Mutex::const_new(());
    let _one = ONE.lock().await;
    if find_runtime(c, env).is_some() {
        return Ok(());
    }
    make_home(&c.home);
    download_runtime(&c.home.join("runtime")).await?;
    let at = installed_runtime(&c.home);
    if at.exists() {
        Ok(())
    } else {
        Err(format!("The package holds no {}", at.display()))
    }
}

/// Puts the package under `dir`, where npm would have put it. Nothing of it is there before all
/// of it is.
pub async fn download_runtime(dir: &Path) -> Result<(), String> {
    let part = dir.join(format!(".part-{}", std::process::id()));
    let done = download(dir, &part).await;
    let _ = fs::remove_dir_all(&part);
    done
}

async fn download(dir: &Path, part: &Path) -> Result<(), String> {
    let p = platform();
    let sum = SUMS.iter().find(|(name, _)| *name == p);
    let (_, sum) = sum.ok_or("There is no runtime for this machine")?;
    let name = format!("copilot-sdk-{p}");
    let from =
        format!("https://registry.npmjs.org/@microsoft/{name}/-/{name}-{RUNTIME_VERSION}.tgz");
    let why = |e: io::Error| e.to_string();
    let within = dir.join("node_modules/@microsoft");
    fs::create_dir_all(&within).map_err(why)?;
    fs::create_dir_all(part).map_err(why)?;
    let file = part.join("runtime.tgz");
    let (to, into) = (file.display().to_string(), part.display().to_string());
    let get = [
        "--fail",
        "--location",
        "--proto",
        "=https",
        "--retry",
        "3",
        // It waits for minutes otherwise where the network takes everything and answers nothing.
        "--connect-timeout",
        "15",
        "--speed-time",
        "60",
        "--progress-bar",
        "--output",
    ];
    run("curl", &[&get[..], &[&to, &from]].concat()).await?;
    if !is_ours(&file, sum).map_err(why)? {
        return Err(format!("What came from {from} isn't what it should be"));
    }
    run("tar", &["-xzf", &to, "-C", &into]).await?;
    let at = within.join(&name);
    put(&part.join("package"), &at, &part.join("old")).map_err(why)
}

/// Puts `new` in the place of `at`, whose earlier one stays there when that fails.
fn put(new: &Path, at: &Path, old: &Path) -> std::io::Result<()> {
    let before = at.exists();
    if before {
        fs::rename(at, old)?;
    }
    let done = fs::rename(new, at);
    if done.is_err() && before {
        fs::rename(old, at)?;
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_there_stays_when_the_new_one_cant_take_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let [new, at, old] = ["new", "at", "old"].map(|n| dir.path().join(n));
        fs::write(&at, "one").unwrap();
        assert!(put(&new, &at, &old).is_err());
        assert_eq!(fs::read_to_string(&at).unwrap(), "one");
        fs::write(&new, "two").unwrap();
        put(&new, &at, &old).unwrap();
        assert_eq!(fs::read_to_string(&at).unwrap(), "two");
        assert_eq!(fs::read_to_string(&old).unwrap(), "one");
    }

    #[tokio::test]
    async fn no_network_is_said_in_words() {
        let nobody = "http://127.0.0.1:9/";
        let said = run("curl", &["--silent", "--noproxy", "*", nobody]).await;
        assert!(
            said.unwrap_err()
                .starts_with("npm's registry can't be reached")
        );
        let said = run("curl", &["--silent", "nothing://here"]).await;
        assert!(said.unwrap_err().starts_with("curl stopped with"));
    }

    #[test]
    fn the_sums_are_those_of_the_version_that_is_fetched() {
        assert_eq!(
            SUMS_ARE_FOR, RUNTIME_VERSION,
            "RUNTIME_VERSION is another one now. Put the new sums in SUMS, from \
             `npm view @microsoft/copilot-sdk-PLATFORM@{RUNTIME_VERSION} dist.integrity` for each \
             platform there, and then the version in SUMS_ARE_FOR."
        );
    }

    #[test]
    fn this_machine_has_a_sum() {
        assert!(SUMS.iter().any(|(name, _)| *name == platform()));
        for (_, sum) in SUMS {
            assert_eq!(STANDARD.decode(sum).unwrap().len(), 64);
        }
    }

    #[test]
    fn another_file_is_told_apart() {
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("f");
        fs::write(&f, "abc").unwrap();
        let abc = "3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw==";
        assert!(is_ours(&f, abc).unwrap());
        assert!(!is_ours(&f, SUMS[0].1).unwrap());
    }
}
