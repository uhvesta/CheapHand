//! Commands that are asked about even where everything else runs, because nothing brings back
//! what they destroy.

use std::path::Path;

use super::{Script, Word, unwrapped};

/// Why the script needs a person to look at it, if it does.
pub(crate) fn danger(s: &Script, cwd: &Path, home: &Path) -> Option<&'static str> {
    for c in &s.commands {
        if c.redirects
            .iter()
            .any(|r| r.writes && device(&r.target.text))
        {
            return Some("It writes to a disk itself.");
        }
        let mut words = unwrapped(&c.words);
        while words
            .first()
            .is_some_and(|w| matches!(w.text.as_str(), "sudo" | "doas"))
        {
            words = &words[1..];
            while words.first().is_some_and(|w| w.text.starts_with('-')) {
                words = &words[1..];
            }
            words = unwrapped(words);
        }
        let Some((first, args)) = words.split_first() else {
            continue;
        };
        let name = first.text.rsplit('/').next().unwrap_or_default();
        match name {
            "rm" => {
                let deep = args.iter().any(|a| {
                    a.text == "--recursive"
                        || (a.text.starts_with('-')
                            && !a.text.starts_with("--")
                            && a.text.contains(['r', 'R']))
                });
                if deep
                    && args
                        .iter()
                        .any(|a| !a.text.starts_with('-') && vital(a, cwd, home))
                {
                    return Some(
                        "It deletes a folder that this machine or your account depends on.",
                    );
                }
            }
            "dd" if args
                .iter()
                .any(|a| a.text.strip_prefix("of=").is_some_and(device)) =>
            {
                return Some("It writes to a disk itself.");
            }
            _ if name == "mkfs"
                || name.starts_with("mkfs.")
                || matches!(name, "wipefs" | "fdisk" | "diskutil") =>
            {
                return Some("It works on a disk itself.");
            }
            _ => {}
        }
    }
    None
}

fn device(path: &str) -> bool {
    path.strip_prefix("/dev/").is_some_and(|d| {
        [
            "sd", "hd", "vd", "nvme", "disk", "rdisk", "mmcblk", "mapper/",
        ]
        .iter()
        .any(|p| d.starts_with(p))
    })
}

/// `/`, a folder at the top, the home folder or one above it, however it is written.
fn vital(w: &Word, cwd: &Path, home: &Path) -> bool {
    let home_text = home.to_string_lossy();
    let mut t = w.text.clone();
    for name in ["${HOME}", "$HOME", "~"] {
        if let Some(rest) = t
            .strip_prefix(name)
            .filter(|r| r.is_empty() || r.starts_with('/'))
        {
            t = format!("{home_text}{rest}");
        }
    }
    // An unset variable in front leaves the rest of the path: `rm -rf $X/`.
    if let Some(rest) = t.strip_prefix('$') {
        let at = rest.find('/');
        return at.is_some_and(|i| rest[i..].trim_matches(['/', '*', '.']).is_empty());
    }
    let whole = t.trim_end_matches('*').trim_end_matches('/');
    let mut p = std::path::PathBuf::new();
    for c in cwd
        .join(
            if whole.is_empty() && t.starts_with(['/', '*']) && t.starts_with('/') {
                "/"
            } else {
                whole
            },
        )
        .components()
    {
        if c == std::path::Component::ParentDir {
            p.pop();
        } else if c != std::path::Component::CurDir {
            p.push(c);
        }
    }
    p.components().count() <= 2 && !matches!(p.to_str(), Some("/tmp")) || home.starts_with(&p)
}

#[cfg(test)]
mod tests {
    use super::super::parse;
    use super::*;

    #[test]
    fn what_cant_be_undone_is_noticed() {
        let check = |s: &str| {
            danger(&parse(s), Path::new("/home/me/work"), Path::new("/home/me")).is_some()
        };
        for s in [
            "rm -rf /",
            "rm -rf /*",
            "rm -r -f ~",
            "rm -rf ~/",
            "rm -rf $HOME",
            "rm -rf \"${HOME}\"/*",
            "sudo rm -rf /usr",
            "sudo -n rm --recursive /etc",
            "/bin/rm -Rf /home",
            "cd x && rm -rf ../..",
            "rm -rf $UNSET/*",
            "rm -rf $UNSET/",
            "dd if=/dev/zero of=/dev/sda",
            "echo x > /dev/nvme0n1",
            "mkfs.ext4 /dev/sdb1",
            "echo $(rm -rf ~)",
        ] {
            assert!(check(s), "{s}");
        }
        for s in [
            "rm -rf target",
            "rm -rf ./build/*",
            "rm -rf ~/work/x",
            "rm a",
            "rm -rf /tmp/x",
            "rm -rf /home/me/work/node_modules",
            "echo x > /dev/null",
            "rm -rf $DIR",
            "rm -rf $DIR/out",
        ] {
            assert!(!check(s), "{s}");
        }
    }
}
