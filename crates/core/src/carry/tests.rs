//! Two machines are two home directories here.

use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use cheaphand_protocol::{Attachment, Going, How, Room, RoomRoot, Rule, Take, Went};

use super::*;
use crate::config::Env;
use crate::snapshot::{Shadow, Snap, TurnFiles};
use crate::store::{SessionInfo, load_about, load_session, save_about, save_session};
use crate::turns::{Turn, Turns};

struct Machine {
    user: PathBuf,
    home: PathBuf,
    env: Env,
}

impl Machine {
    fn new(dir: &Path, user: &str) -> Self {
        let user = dir.join(user);
        let home = user.join(".cheaphand");
        fs::create_dir_all(&home).unwrap();
        let of = |k: &str, v: &Path| (k.to_owned(), v.display().to_string());
        let env = Env::from([
            of("HOME", &user),
            of("CHEAPHAND_HOME", &home),
            of("COPILOT_HOME", &user.join(".copilot")),
            ("PATH".to_owned(), std::env::var("PATH").unwrap()),
        ]);
        Self { user, home, env }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.user.join(path)
    }

    fn write(&self, path: &str, text: &str) {
        let at = self.at(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.at(path)).unwrap_or_default()
    }

    /// Runs a script in a folder.
    fn sh(&self, at: &str, script: &str) -> String {
        let out = Command::new("sh")
            .args(["-ec", script])
            .current_dir(self.at(at))
            .env("HOME", &self.user)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs([
                ("GIT_AUTHOR_NAME", "Ann"),
                ("GIT_AUTHOR_EMAIL", "ann@example.org"),
                ("GIT_COMMITTER_NAME", "Ann"),
                ("GIT_COMMITTER_EMAIL", "ann@example.org"),
                ("GIT_CONFIG_COUNT", "2"),
                ("GIT_CONFIG_KEY_0", "protocol.file.allow"),
                ("GIT_CONFIG_VALUE_0", "always"),
                ("GIT_CONFIG_KEY_1", "init.defaultBranch"),
                ("GIT_CONFIG_VALUE_1", "main"),
            ])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{script}: {said}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    fn session(&self, id: &str, cwd: &str) -> SessionInfo {
        let s = SessionInfo {
            id: id.to_owned(),
            cwd: in_root(&self.user, cwd),
            title: format!("Title of {id}"),
            ..SessionInfo::default()
        };
        save_session(&self.home, &s).unwrap();
        let folder = self.home.display();
        self.write(
            &format!(".copilot/session-state/{id}/events.jsonl"),
            &format!(
                "{{\"type\":\"user.message\",\"data\":{{\"content\":\"look at {folder}/sessions/{id}/pills/one.md\"}}}}\n"
            ),
        );
        self.write(
            &format!(".copilot/session-state/{id}/workspace.yaml"),
            &format!("id: {id}\ncwd: {}\n", s.cwd.display()),
        );
        s
    }

    fn info(&self, id: &str) -> SessionInfo {
        load_session(&self.home, id).unwrap()
    }
}

fn two() -> (tempfile::TempDir, Machine, Machine) {
    let dir = tempfile::tempdir().unwrap();
    let at = fs::canonicalize(dir.path()).unwrap();
    let (a, b) = (Machine::new(&at, "ann"), Machine::new(&at, "ben"));
    (dir, a, b)
}

/// All that a front end does with the two servers, up to where the sessions show on the second.
fn carried(a: &Machine, b: &Machine, take: &Take) -> Result<(Room, String, String), String> {
    let ids = [take.session.clone()];
    let g = look(&a.home, &a.env, &ids, take.bare)?;
    let r = room(&b.home, &b.env, &g, &[]);
    if !r.no.is_empty() {
        return Err(r.no);
    }
    let p = pack(&a.home, &a.env, &ids, take, &r)?;
    let mut at = begin_part(&b.home, &p)?;
    while at < p.bytes {
        let data = read_parcel(&a.home, &p.id, at, 1000)?;
        at = write_part(&b.home, &p.id, at, &data)?;
    }
    let placed = place(&b.home, &b.env, &p.id, &r)?;
    is_same(&a.home, &p.id)?;
    Ok((r, p.id, placed.cwd))
}

fn moved(a: &Machine, b: &Machine, take: &Take) -> Result<(Room, String), String> {
    let (r, id, cwd) = carried(a, b, take)?;
    for s in left_at(&a.home, &id)? {
        let mut about = load_about(&a.home, &s);
        about.went = Some(Went::default());
        save_about(&a.home, &s, &about).unwrap();
    }
    drop_move(&a.home, &id);
    settle(&b.home, &b.env, &id)?;
    Ok((r, cwd))
}

fn take(id: &str) -> Take {
    Take {
        session: id.to_owned(),
        ..Take::default()
    }
}

/// All files in a folder with what is in them, but for Git's own.
fn files(at: &Path) -> BTreeSet<(String, String)> {
    fn go(root: &Path, at: &Path, out: &mut BTreeSet<(String, String)>) {
        for e in fs::read_dir(at).unwrap().flatten() {
            let path = e.path();
            if e.file_name() == ".git" {
                continue;
            }
            let name = path.strip_prefix(root).unwrap().display().to_string();
            let m = fs::symlink_metadata(&path).unwrap();
            if m.is_dir() {
                go(root, &path, out);
            } else if m.is_symlink() {
                out.insert((
                    name,
                    format!("-> {}", fs::read_link(&path).unwrap().display()),
                ));
            } else {
                let x = m.permissions().mode() & 0o100;
                let text = String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned();
                out.insert((name, format!("{x:o} {text}")));
            }
        }
    }
    let mut out = BTreeSet::new();
    go(at, at, &mut out);
    out
}

const STAND: &str = "git status --porcelain=v2 --branch; git diff --cached; git diff; \
    git log --all --decorate=full --format='%H %D' | sort; cat .git/MERGE_HEAD 2>/dev/null || true";

/// A repository with a remote, and changes of every kind.
fn shop(a: &Machine) {
    a.sh(
        "",
        "git init -q --bare far.git; git clone -q far.git shop 2>/dev/null",
    );
    a.write("shop/a.txt", "one\n");
    a.write("shop/b.txt", "b\n");
    a.write("shop/gone.txt", "gone\n");
    a.write("shop/.gitignore", ".env\ntarget/\nlocal.json\n");
    a.write("shop/dir with space/ü.txt", "ü\n");
    a.sh(
        "shop",
        "ln -s a.txt link; git add .; git commit -qm first; git push -q origin main; git tag v1;
         git checkout -qb work; echo two >>a.txt; git commit -qam second",
    );
    a.write("shop/a.txt", "one\ntwo\nthree\n");
    a.sh(
        "shop",
        "git add a.txt; echo four >>a.txt; rm gone.txt; echo new >new.txt; chmod +x b.txt;
         echo KEY=1 >.env; mkdir target; echo big >target/x; echo '{}' >local.json",
    );
}

#[test]
fn unfinished_work_goes_as_it_stands() {
    let (_dir, a, b) = two();
    shop(&a);
    a.session("s1", "shop");
    let g = look(&a.home, &a.env, &["s1".into()], false).unwrap();
    let asks: Vec<_> = g.asks.iter().map(|f| (f.path.as_str(), f.secret)).collect();
    let at = |p: &str| a.at(p).display().to_string();
    assert_eq!(
        asks,
        [
            (at("shop/.env").as_str(), true),
            (at("shop/local.json").as_str(), false)
        ]
    );
    let c = g.roots[0].plots[0].git.clone().unwrap();
    assert_eq!((c.branch.as_str(), c.ahead, c.changed), ("work", 1, 4));

    let (r, cwd) = moved(&a, &b, &take("s1")).unwrap();
    assert_eq!(r.roots[0].how, How::New);
    assert_eq!(cwd, b.at("shop").display().to_string());
    let mut want = files(&a.at("shop"));
    want.retain(|f| !f.0.starts_with("target") && f.0 != ".env" && f.0 != "local.json");
    assert_eq!(files(&b.at("shop")), want);
    assert_eq!(b.sh("shop", STAND), a.sh("shop", STAND));
    b.sh("shop", "git fsck --full --strict --no-dangling");
    // Nothing went to the remote.
    assert_eq!(a.sh("far.git", "git branch --list | wc -l"), "1");

    let s = b.info("s1");
    assert_eq!(
        (s.cwd.clone(), s.title.as_str()),
        (b.at("shop"), "Title of s1")
    );
    assert!(s.came.contains("/shop there is"), "{}", s.came);
    assert!(s.came.contains(".env"), "{}", s.came);
    let talk = b.read(".copilot/session-state/s1/events.jsonl");
    let pill = b
        .home
        .join("sessions/s1/pills/one.md")
        .display()
        .to_string();
    assert!(talk.contains(&pill), "{talk}");
    let space = b.read(".copilot/session-state/s1/workspace.yaml");
    assert!(
        space.contains(&b.at("shop").display().to_string()),
        "{space}"
    );
    assert!(fs::read_dir(moves(&b.home)).unwrap().next().is_none());
}

#[test]
fn it_can_come_back_and_go_again() {
    let (_dir, a, b) = two();
    shop(&a);
    a.session("s1", "shop");
    moved(&a, &b, &take("s1")).unwrap();
    b.sh(
        "shop",
        "echo five >>a.txt; git add new.txt; git commit -qm third; rm b.txt",
    );
    let (r, cwd) = moved(&b, &a, &take("s1")).unwrap();
    // The folder is as it was left, so its changes are no others'.
    assert_eq!(r.roots[0].how, How::There, "{}", r.roots[0].why);
    assert_eq!(cwd, a.at("shop").display().to_string());
    assert_eq!(b.sh("shop", STAND), a.sh("shop", STAND));
    // What Git ignores never left.
    assert_eq!(a.read("shop/.env"), "KEY=1\n");
    assert_eq!(a.read("shop/target/x"), "big\n");
    a.sh("shop", "git fsck --full --strict --no-dangling");
    assert!(load_about(&a.home, "s1").went.is_none());
    a.sh("shop", "echo six >>a.txt");
    moved(&a, &b, &take("s1")).unwrap();
    assert_eq!(b.sh("shop", STAND), a.sh("shop", STAND));
}

#[test]
fn a_folder_with_other_changes_stays_as_it_is() {
    let (_dir, a, b) = two();
    shop(&a);
    b.sh(
        "",
        &format!("git clone -q {} shop", a.at("far.git").display()),
    );
    b.sh("shop", "echo mine >mine.txt; git branch other");
    let was = (files(&b.at("shop")), b.sh("shop", STAND));
    a.session("s1", "shop");
    let (r, cwd) = moved(&a, &b, &take("s1")).unwrap();
    assert_eq!(r.roots[0].how, How::Beside);
    assert!(
        r.roots[0].why.contains("changes of its own"),
        "{}",
        r.roots[0].why
    );
    assert_eq!(cwd, b.at("shop-work").display().to_string());
    assert_eq!((files(&b.at("shop")), b.sh("shop", STAND)), was);
    assert_eq!(b.sh("shop-work", STAND), a.sh("shop", STAND));
}

#[test]
fn a_clean_folder_of_the_same_repository_is_used() {
    let (_dir, a, b) = two();
    shop(&a);
    b.sh(
        "",
        &format!("git clone -q {} shop", a.at("far.git").display()),
    );
    b.write("shop/.env", "OWN=1\n");
    b.sh("shop", "git branch other");
    let g = look(&a.home, &a.env, &["s1".into()], false);
    assert!(g.is_err());
    a.session("s1", "shop");
    let g = look(&a.home, &a.env, &["s1".into()], false).unwrap();
    let r = room(&b.home, &b.env, &g, &[]);
    assert_eq!(r.roots[0].how, How::There, "{}", r.roots[0].why);
    // Only what it lacks is sent.
    assert!(!r.roots[0].plots[0].tips.is_empty());
    let chosen = Take {
        files: vec![a.at("shop/.env").display().to_string()],
        ..take("s1")
    };
    moved(&a, &b, &chosen).unwrap();
    let mut want = files(&a.at("shop"));
    want.retain(|f| !f.0.starts_with("target") && f.0 != ".env" && f.0 != "local.json");
    want.insert((".env".into(), "0 OWN=1\n".into()));
    assert_eq!(files(&b.at("shop")), want);
    assert_eq!(
        b.sh(
            "shop",
            "git diff; git diff --cached; git rev-parse HEAD other"
        ),
        {
            let own = a.sh("shop", "git diff; git diff --cached; git rev-parse HEAD");
            format!("{own}\n{}", a.sh("shop", "git rev-parse origin/main"))
        }
    );
    // One whose branch has something of its own isn't.
    let (_dir, a, b) = two();
    shop(&a);
    b.sh(
        "",
        &format!("git clone -q {} shop", a.at("far.git").display()),
    );
    b.sh(
        "shop",
        "git checkout -qb work; echo x >x; git add x; git commit -qm x; git checkout -q main",
    );
    a.session("s1", "shop");
    let (r, _) = moved(&a, &b, &take("s1")).unwrap();
    assert_eq!(r.roots[0].how, How::Beside);
    assert!(
        r.roots[0].why.contains("commits of its own"),
        "{}",
        r.roots[0].why
    );
}

#[test]
fn picked_files_go_along() {
    let (_dir, a, b) = two();
    shop(&a);
    a.sh(
        "shop",
        "chmod 600 .env; mkdir -p target/deep; ln -s ../x target/deep/l; chmod +x target/x",
    );
    a.session("s1", "shop");
    let chosen = Take {
        files: ["shop/.env", "shop/target/"]
            .map(|p| a.user.display().to_string() + "/" + p)
            .into(),
        ..take("s1")
    };
    moved(&a, &b, &chosen).unwrap();
    let mut want = files(&a.at("shop"));
    want.retain(|f| f.0 != "local.json");
    assert_eq!(files(&b.at("shop")), want);
    let mode = fs::metadata(b.at("shop/.env"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_merge_goes_on_there() {
    let (_dir, a, b) = two();
    a.write("shop/a.txt", "one\n");
    a.sh(
        "shop",
        "git init -q; git config user.name Ann2; git add .; git commit -qm first; git checkout -qb x;
         echo x >a.txt; git commit -qam x; git checkout -q main; echo y >a.txt; git commit -qam y;
         git merge x >/dev/null 2>&1 || true",
    );
    a.session("s1", "shop");
    moved(&a, &b, &take("s1")).unwrap();
    assert_eq!(files(&b.at("shop")), files(&a.at("shop")));
    let of = "git status --porcelain=v2; git ls-files --stage; cat .git/MERGE_HEAD .git/MERGE_MSG; git config user.name";
    assert_eq!(b.sh("shop", of), a.sh("shop", of));
    b.sh(
        "shop",
        "echo z >a.txt; git commit -qam merged; git log --merges --oneline | grep merged",
    );
    // A rebase has more to it.
    a.sh(
        "shop",
        "git merge --abort; git rebase x >/dev/null 2>&1 || true",
    );
    let why = look(&a.home, &a.env, &["s1".into()], false).unwrap_err();
    assert!(why.contains("A rebase is under way"), "{why}");
}

#[test]
fn a_folder_without_git_goes_and_a_space_with_all_in_it() {
    let (_dir, a, b) = two();
    a.write("notes/one.md", "1\n");
    a.write("notes/.env", "KEY=2\n");
    a.session("s1", "notes");
    let (_, cwd) = moved(&a, &b, &take("s1")).unwrap();
    assert_eq!(cwd, b.at("notes").display().to_string());
    assert_eq!(b.read("notes/one.md"), "1\n");
    assert!(!b.at("notes/.env").exists());
    assert!(!b.at("notes/.git").exists());
    // And back, where the file with the key is still.
    b.write("notes/two.md", "2\n");
    moved(&b, &a, &take("s1")).unwrap();
    assert_eq!(
        (a.read("notes/two.md"), a.read("notes/.env")),
        ("2\n".into(), "KEY=2\n".into())
    );

    // Repositories in a folder of cheaphand's, one of them a further checkout.
    let space = a.home.join("spaces/blue-hill");
    fs::create_dir_all(&space).unwrap();
    shop(&a);
    let at = space.strip_prefix(&a.user).unwrap().display().to_string();
    a.write(&format!("{at}/plan.md"), "plan\n");
    a.sh(
        &at,
        "git clone -q ~/far.git shop; cd shop; git checkout -qb p; echo p >p.txt; git add .;
         git commit -qm p; git checkout -qb q; echo q >q.txt; git worktree add -q ../tree -b r main;
         echo r >../tree/r.txt",
    );
    a.session("s2", &format!("{at}/shop"));
    let (r, cwd) = moved(&a, &b, &take("s2")).unwrap();
    assert_eq!(r.roots[0].how, How::New);
    let to = b.home.join("spaces/blue-hill");
    assert_eq!(cwd, to.join("shop").display().to_string());
    assert_eq!(files(&to), files(&space));
    for repo in ["shop", "tree"] {
        let of = format!("{at}/{repo}");
        let stand = "git status --porcelain=v2 --branch; git log --all --format=%H%D | sort; git worktree list | wc -l";
        assert_eq!(b.sh(&of, stand), a.sh(&of, stand));
    }
}

#[test]
fn submodules_and_nested_folders_go_too() {
    let (_dir, a, b) = two();
    a.sh(
        "",
        "git init -q lib; cd lib; echo l >l.txt; git add .; git commit -qm l; cd ..;
         git init -q app; cd app; echo a >a.txt; git add .; git commit -qm a;
         git submodule --quiet add ../lib vendor/lib; git commit -qm sub;
         echo more >>vendor/lib/l.txt",
    );
    a.session("s1", "app");
    moved(&a, &b, &take("s1")).unwrap();
    assert_eq!(files(&b.at("app")), files(&a.at("app")));
    assert_eq!(b.sh("app", "git diff"), a.sh("app", "git diff"));
    assert_eq!(
        b.sh("app/vendor/lib", "git rev-parse HEAD"),
        a.sh("app/vendor/lib", "git rev-parse HEAD")
    );
}

#[test]
fn large_files_go_as_they_are() {
    let (_dir, a, b) = two();
    let big = "x".repeat(12 << 20);
    a.write("shop/kept.bin", &big);
    a.sh("shop", "git init -q; git add .; git commit -qm big");
    a.write("shop/new.bin", &(big.clone() + "new"));
    a.session("s1", "shop");
    let ids = ["s1".to_owned()];
    let g = look(&a.home, &a.env, &ids, false).unwrap();
    let r = room(&b.home, &b.env, &g, &[]);
    let p = pack(&a.home, &a.env, &ids, &take("s1"), &r).unwrap();
    // The one that is in a commit is sent once, and well packed.
    assert!(p.bytes < (13 << 20), "{}", p.bytes);
    moved(&a, &b, &take("s1")).unwrap();
    assert_eq!(files(&b.at("shop")), files(&a.at("shop")));
    b.sh(
        "shop",
        "git diff --exit-code; test $(git status --porcelain | wc -l) = 1",
    );
}

#[test]
fn rewinds_work_there_and_keys_stay_out_of_them() {
    let (_dir, a, b) = two();
    shop(&a);
    a.session("s1", "shop");
    let shadow = Shadow::open(&a.home, &a.at("shop")).unwrap();
    let before = shadow.take().unwrap();
    a.write("shop/new.txt", "changed\n");
    a.write("shop/keys/id_rsa", "secret\n");
    let after = shadow.take().unwrap();
    let files = shadow.changes(&before.tree, &after.tree).unwrap();
    let turn = Turn {
        event: "e1".into(),
        before: before.clone(),
        after: after.clone(),
        files,
        loose: false,
    };
    Turns {
        turns: vec![turn],
        back: None,
    }
    .save(&a.home, "s1");
    drop(shadow);
    moved(&a, &b, &take("s1")).unwrap();
    assert!(!b.at("shop/keys/id_rsa").exists());
    let t = Turns::load(&b.home, "s1").0.turns.remove(0);
    let there = Shadow::open(&b.home, &b.at("shop")).unwrap();
    assert!(
        !there
            .files(&t.after.tree)
            .unwrap()
            .contains(&"keys/id_rsa".to_owned())
    );
    let now: Snap = there.take().unwrap();
    assert_eq!(now.tree, t.after.tree);
    let plan = there.plan(&[TurnFiles {
        before: t.before.clone(),
        after: t.after,
        loose: false,
    }]);
    let plan = plan.unwrap();
    let names: Vec<_> = plan.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, ["new.txt"]);
    there
        .restore(&t.before.tree, &now.tree, &["new.txt".into()])
        .unwrap();
    assert_eq!(b.read("shop/new.txt"), "new\n");
}

#[test]
fn what_was_allowed_there_is_asked_here() {
    let (_dir, a, b) = two();
    a.write("notes/one.md", "1\n");
    let mut s = a.session("s1", "notes");
    let rule = |v: &str| -> Rule {
        serde_json::from_value(
            serde_json::json!({"verdict": v, "rule": "shell(x)", "keep": "session"}),
        )
        .unwrap()
    };
    s.rules = vec![rule("allow"), rule("deny")];
    s.permissions = Some(cheaphand_protocol::Permissions::All);
    s.profile = "nowhere".into();
    save_session(&a.home, &s).unwrap();
    let got = a.home.join("received/pic.png");
    fs::create_dir_all(got.parent().unwrap()).unwrap();
    fs::write(&got, "png").unwrap();
    let mut about = load_about(&a.home, "s1");
    about.attachments = vec![Attachment {
        target: got.display().to_string(),
        ..Attachment::default()
    }];
    save_about(&a.home, "s1", &about).unwrap();
    let g = look(&a.home, &a.env, &["s1".into()], false).unwrap();
    let r = room(&b.home, &b.env, &g, &[]);
    assert!(
        r.misses.iter().any(|m| m.contains("nowhere")),
        "{:?}",
        r.misses
    );
    moved(&a, &b, &take("s1")).unwrap();
    let s = b.info("s1");
    assert_eq!(
        (s.rules.len(), s.permissions, s.profile.as_str()),
        (1, None, "")
    );
    let here = b.home.join("received/pic.png");
    assert_eq!(
        load_about(&b.home, "s1").attachments[0].target,
        here.display().to_string()
    );
    assert_eq!(fs::read_to_string(here).unwrap(), "png");
}

#[test]
fn only_the_conversation_goes_where_the_files_cant() {
    let (_dir, a, b) = two();
    a.session("s1", "");
    let g = look(&a.home, &a.env, &["s1".into()], false).unwrap();
    assert!(g.roots[0].bare.contains("home directory"));
    let (r, cwd) = moved(&a, &b, &take("s1")).unwrap();
    assert_eq!(
        (r.roots[0].how, cwd),
        (How::Bare, b.user.display().to_string())
    );
    // One that nothing was said in yet.
    a.write("draft/x", "x");
    a.session("s3", "draft");
    fs::remove_dir_all(a.at(".copilot/session-state/s3")).unwrap();
    moved(&a, &b, &take("s3")).unwrap();
    assert_eq!(b.info("s3").title, "Title of s3");
    assert!(!b.at(".copilot/session-state/s3").exists());
    a.write("gone/x", "x");
    a.session("s2", "gone");
    fs::remove_dir_all(a.at("gone")).unwrap();
    let (_, cwd) = moved(&a, &b, &take("s2")).unwrap();
    assert!(Path::new(&cwd).starts_with(b.home.join("spaces")), "{cwd}");
}

#[test]
fn what_is_broken_off_leaves_no_trace() {
    let (_dir, a, b) = two();
    shop(&a);
    b.sh(
        "",
        &format!("git clone -q {} shop", a.at("far.git").display()),
    );
    let was = (files(&b.at("shop")), b.sh("shop", STAND));
    a.session("s1", "shop");
    // It is laid out, and then nobody says that it goes.
    let (r, id, _) = carried(&a, &b, &take("s1")).unwrap();
    assert_eq!(r.roots[0].how, How::There);
    assert!(load_session(&b.home, "s1").is_none());
    drop_move(&b.home, &id);
    assert_eq!((files(&b.at("shop")), b.sh("shop", STAND)), was);
    assert!(!b.at(".copilot/session-state/s1").exists());
    assert!(settle(&b.home, &b.env, &id).is_err());

    // A piece is wrong.
    let ids = ["s1".to_owned()];
    let p = pack(&a.home, &a.env, &ids, &take("s1"), &r).unwrap();
    assert_eq!(p.id, id, "the same one is as good");
    let mut data = read_parcel(&a.home, &p.id, 0, p.bytes as usize).unwrap();
    assert_eq!(begin_part(&b.home, &p).unwrap(), 0);
    assert_eq!(write_part(&b.home, &p.id, 0, &data[..500]).unwrap(), 500);
    assert!(write_part(&b.home, &p.id, 600, &data[600..700]).is_err());
    // It goes on where it was, and what came twice counts once.
    assert_eq!(begin_part(&b.home, &p).unwrap(), 500);
    assert_eq!(
        write_part(&b.home, &p.id, 400, &data[400..700]).unwrap(),
        700
    );
    data[900] ^= 1;
    write_part(&b.home, &p.id, 700, &data[700..]).unwrap();
    let why = place(&b.home, &b.env, &p.id, &r).unwrap_err();
    assert!(why.contains("isn't what was sent"), "{why}");
    assert_eq!((files(&b.at("shop")), b.sh("shop", STAND)), was);
    assert_eq!(begin_part(&b.home, &p).unwrap(), 0);

    // Somebody works in either folder meanwhile.
    data[900] ^= 1;
    write_part(&b.home, &p.id, 0, &data).unwrap();
    b.write("shop/mine", "x");
    let why = place(&b.home, &b.env, &p.id, &r).unwrap_err();
    assert!(why.contains("changes of its own by now"), "{why}");
    assert_eq!(b.read("shop/mine"), "x");
    assert!(is_same(&a.home, &p.id).is_ok());
    a.write("shop/a.txt", "other");
    assert!(is_same(&a.home, &p.id).is_err());
    let new = pack(&a.home, &a.env, &ids, &take("s1"), &r).unwrap();
    assert_ne!(new.id, p.id);
    assert!(read_parcel(&a.home, &p.id, 0, 1).is_err());
}

#[test]
fn files_that_no_copy_has_are_put_back_too() {
    let (_dir, a, b) = two();
    shop(&a);
    let big = |end: &str| "x".repeat(12 << 20) + end;
    a.write("shop/in git.bin", &big("one"));
    a.write("shop/goes.bin", &big("goes"));
    a.sh(
        "shop",
        "git stash -q; git checkout -q main; git add *.bin; git commit -qm big;
         git push -q origin main; git checkout -q work; git merge -q main; git stash pop -q",
    );
    b.sh(
        "",
        &format!("git clone -q {} shop", a.at("far.git").display()),
    );
    let was = (files(&b.at("shop")), b.sh("shop", STAND));
    a.sh("shop", "rm goes.bin");
    a.write("shop/in git.bin", &big("two"));
    a.write("shop/new/deep/new.bin", &big("new"));
    a.session("s1", "shop");
    let chosen = Take {
        files: vec![a.at("shop/.env").display().to_string()],
        ..take("s1")
    };
    let (r, id, _) = carried(&a, &b, &chosen).unwrap();
    assert_eq!(r.roots[0].how, How::There, "{}", r.roots[0].why);
    assert_eq!(b.read("shop/.env"), "KEY=1\n");
    assert!(b.at("shop/new/deep/new.bin").exists() && !b.at("shop/goes.bin").exists());
    assert!(b.read("shop/in git.bin").ends_with("two"));
    drop_move(&b.home, &id);
    let now = (files(&b.at("shop")), b.sh("shop", STAND));
    let names = |f: &BTreeSet<(String, String)>| f.iter().map(|f| f.0.clone()).collect::<Vec<_>>();
    assert_eq!(names(&now.0), names(&was.0));
    assert!(now == was);
    assert!(!b.at("shop/new").exists());
}

#[test]
fn nothing_gets_out_of_its_place() {
    let (_dir, _a, b) = two();
    let other = b.at("other");
    fs::create_dir_all(&other).unwrap();
    let put = |what: What, plots: Vec<Laid>| {
        let index = Index {
            format: FORMAT,
            session: "s1".into(),
            sessions: vec![Packed {
                id: "s1".into(),
                ..Packed::default()
            }],
            roots: vec![Root {
                path: "/x".into(),
                plots,
                ..Root::default()
            }],
            parts: vec![Part {
                what,
                at: 0,
                len: 1,
            }],
            ..Index::default()
        };
        let mut data = b"x".to_vec();
        data.extend(serde_json::to_vec(&index).unwrap());
        data.extend(1u64.to_be_bytes());
        let p = cheaphand_protocol::Parcel {
            id: "m1".into(),
            session: "s1".into(),
            bytes: data.len() as u64,
            sum: pack::hex(&<sha2::Sha256 as sha2::Digest>::digest(&data)),
        };
        begin_part(&b.home, &p).unwrap();
        write_part(&b.home, "m1", 0, &data).unwrap();
        let r = Room {
            roots: vec![RoomRoot {
                path: b.at("new").display().to_string(),
                ..RoomRoot::default()
            }],
            ..Room::default()
        };
        let out = place(&b.home, &b.env, "m1", &r).unwrap_err();
        drop_move(&b.home, "m1");
        out
    };
    let file = |path: &str| What::File {
        root: 0,
        plot: 0,
        path: path.into(),
        mode: 0o644,
        large: false,
    };
    let laid = |at: &str| {
        vec![Laid {
            at: at.into(),
            ..Laid::default()
        }]
    };
    for (what, plots) in [
        (file("../../other/x"), laid("")),
        (file("/etc/x"), laid("")),
        (file(".git/hooks/post-checkout"), laid("")),
        (file("x"), laid("../other")),
        (file("x"), laid(".git/hooks")),
        (
            What::Record {
                session: "s1".into(),
                path: "../s2/session.json".into(),
            },
            laid(""),
        ),
        (
            What::Talk {
                session: "../x".into(),
                path: "a".into(),
            },
            laid(""),
        ),
        (
            What::Received {
                name: "../../x".into(),
            },
            laid(""),
        ),
    ] {
        let why = put(what.clone(), plots);
        assert!(why.contains("which can't be"), "{what:?}: {why}");
    }
    assert!(
        begin_part(
            &b.home,
            &cheaphand_protocol::Parcel {
                id: "../x".into(),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert!(!b.at("new").exists());
}

#[test]
fn one_that_is_here_doesnt_come_twice() {
    let (_dir, a, b) = two();
    a.write("notes/one.md", "1\n");
    b.write("notes/one.md", "1\n");
    a.session("s1", "notes");
    b.session("s1", "notes");
    let why = moved(&a, &b, &take("s1")).unwrap_err();
    assert!(why.contains("has this session already"), "{why}");
    let old = Going {
        version: "999.0.0".into(),
        ..Going::default()
    };
    // What a test is built as has no version to go by.
    let r = room(&b.home, &b.env, &old, &[]);
    assert!(
        cheaphand_protocol::VERSION.contains('.') && !r.no.is_empty(),
        "{:?}",
        r.no
    );
}
