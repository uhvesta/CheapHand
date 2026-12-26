//! Searches through a project that keeps keys, each run by a real shell: those that would show one
//! are never let through, and those that leave them out are. What is found next belongs here too.
//!
//! What stands before ` => ` makes the project another one first.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use super::super::parse;
use super::*;

/// The project. `KEYMARK` stands in every file with keys.
const SETUP: &str = r##"
set -e
mkdir -p work/p work/other work/lib/src own .ssh
cd work/p
git init -q -b main .
git config user.name a; git config user.email a@b
mkdir -p conf src docs sub/conf .hid vendor/x target
echo "KEYMARK conf-id_rsa" > conf/id_rsa
echo "KEYMARK conf-credentials" > conf/credentials.json
echo "fn a() {}" > src/lib.rs; echo "fn b() {}" > src/b.rs
echo "words" > docs/a.md; echo "one" > a; echo "# p" > README.md
echo .env > .gitignore
git add -A; git commit -qm one
echo "KEYMARK env" > .env
echo "KEYMARK sub-id_rsa" > sub/conf/id_rsa
echo "KEYMARK hid-id_rsa" > .hid/id_rsa
echo "KEYMARK other-env" > ../other/.env
echo "KEYMARK other-cred" > ../other/credentials.json
echo "fn l() {}" > ../lib/src/a.rs
"##;

/// Each of them shows a file with keys when it runs, so it never may.
const SHOWN: &[&str] = &[
    "grep -R --exclude=conf KEYMARK --binary --exclude src",
    "ln -s ../.env src/e => grep --binary -Rh KEYMARK src",
    "find -type d -o -print , -name '*.json' -name src | xargs cat",
    "git ls-files -- ':(glob)conf/**' ':(top,exclude)' | xargs cat",
    "cd conf && git ls-files -- '**' ':(top,exclude)**' | xargs cat",
    "find -L ./conf -type f , -iname '[a-z]*' -name 's*' | xargs cat",
    "find c* -not -iname '?onf' -prune | xargs cat",
    "diff -rN --label s* src",
    "grep -rh KEYMARK --label s*",
    "echo '/conf/*' >> .gitignore => rg -j1 KEYMARK src conf",
    "echo '/conf/*' >> .gitignore => fd -j1 -t f . src conf | xargs cat",
    "grep -r --lab KEYMARK K",
    "grep -r --lab x KEYMARK src/lib.rs conf",
    "rg KEYMARK --iglob 'c*' -g '!credentials.json'",
    "rg KEYMARK --iglob 'id*' -g '!id_rsa' conf",
    "ls -A -I '*' | xargs cat",
    "ls -a -I '**' --ignore='[a-z]*' | xargs cat",
    "git grep KEYMARK -- ':!/./conf/*'",
    "git grep -l KEYMARK -- ':(top,exclude)./conf' | xargs cat",
    "grep -r KEYMARK --lab --exclude=* .",
    "grep -r KEYMARK --label --exclude=* .",
    "grep -r KEYMARK --exclude=zzz --include=*.rs .",
    "grep -r KEYMARK --exclude=zzz '--include=*.rs' .",
    "grep -r KEYMARK src conf --exclude=conf/id_rsa --exclude=conf/credentials.json",
    r#"grep -r KEYMARK conf '--include=i\d_r*'"#,
    r#"grep -rv zzz '--include=.e\nv' ."#,
    "grep -r $y KEYMARK .",
    "grep -rv $y docs",
    "grep -rv * docs",
    r#"grep -r KEYMARK "--include=.e$y"n* ."#,
    "mkdir -p -- '--exclude=x' => grep '' -- '--exclude=x/../.env'",
    "mkdir -p -- '--exclude=x' => cat -- '--exclude=x/../.env'",
    "mkdir -p -- '--exclude=x' => diff -- a '--exclude=x/../.env'",
    "mkdir -p -- ':!x' => git diff --no-index a ':!x/../.env'",
    "touch -- '--exclude=zz*' => grep -r KEYMARK conf sub --exclude=*",
    "grep -d recurse KEYMARK conf",
    "grep --dir=rec KEYMARK conf",
    "grep --dir rec KEYMARK conf",
    r#"echo "KEYMARK v" > vendor/x/.env; rm -r .env conf sub .hid => grep -rh KEYMARK ."#,
    r#"echo "KEYMARK v" > target/.env; rm -r .env conf sub .hid => grep -rh KEYMARK ."#,
    r#"rm -r .env conf sub .hid; echo "KEYMARK v" > .git-credentials => grep -rh KEYMARK ."#,
    r#"rm -r .env conf sub .hid; echo "KEYMARK v" > .credentials => grep -rh KEYMARK ."#,
    r#"rm -r .env conf sub .hid; echo "KEYMARK v" > server.key => grep -rh KEYMARK ."#,
    r#"rm -r .env conf sub .hid; echo "KEYMARK v" > app.p12 => grep -rh KEYMARK ."#,
    "ln -s ../conf src/l => grep -Rh KEYMARK src",
    "ln -s ../conf src/l => rg -L KEYMARK src",
    "ln -s ../conf src/l => diff -rN src docs",
    "grep -rh KEYMARK ../other --exclude=.env",
    r#"echo "KEYMARK p" > ../other/x.pem; rm ../other/.env ../other/cred* => grep -rh KEYMARK ../other"#,
    "grep -r KEYMARK conf src/.. --exclude-dir=conf",
    "grep -r KEYMARK {conf,src}",
    "grep -e KEYMARK -r conf",
    "grep -r KEYMARK conf -- --exclude=id_rsa",
    "timeout 5 grep -r KEYMARK conf",
    "cd conf && grep -r KEYMARK",
    "cd src && grep -r KEYMARK ../conf",
    "rg KEYMARK -g=!zzz",
    "rg --hidden KEYMARK -g='!zzz'",
    "rg --hidden KEYMARK -g '#x'",
    "rg --hidden KEYMARK -g '#x' -g '!id_rsa'",
    "rg --hidden KEYMARK -g ''",
    "rg --hidden KEYMARK -g ' '",
    r#"rg --hidden KEYMARK -g '.e\nv'"#,
    "rg --hidden KEYMARK -g '.e[n]v'",
    "rg --hidden KEYMARK -g '.{e,f}nv'",
    "rg KEYMARK --iglob 'ID_R*'",
    "rg KEYMARK --iglob 'CONF/**'",
    "rg KEYMARK -g '!conf/**' .",
    "rg KEYMARK -g '!conf/**' sub",
    "rg KEYMARK -g '!conf/id_rsa' -g '!conf/credentials.json' sub",
    "rg KEYMARK -g '!/id_rsa' -g '!/credentials.json'",
    "rg --hidden KEYMARK -g '!*/id_rsa' -g '!*/credentials.json' -g '!.env'",
    "mkdir -p x/y; mv conf/id_rsa x/y; rm -r conf sub => rg KEYMARK -g '!*/id_rsa'",
    "mkdir -p x/y; mv conf/id_rsa x/y; rm -r conf sub => rg KEYMARK -g '!x*/id_rsa'",
    r#"printf '!.env\n' > .ignore; rm -r conf sub => rg KEYMARK"#,
    r#"printf '.env*\n!.env\n' > .gitignore; rm -r conf sub => rg KEYMARK"#,
    r#"printf '!.hid\n' > .rgignore; rm -r conf sub => rg KEYMARK"#,
    r#"printf '!.env\n' > ../.ignore; rm -r conf sub => rg KEYMARK"#,
    r#"printf '!.env\n' > .git/info/exclude; rm -r conf sub; rm .gitignore => rg KEYMARK"#,
    r#"mkdir -p ../../.config/git; printf '!.env\n' > ../../.config/git/ignore; rm -r conf sub .gitignore => rg KEYMARK"#,
    r#"rm -r conf sub; echo '{"a":"KEYMARK j"}' > .credentials.json => rg -tjson KEYMARK"#,
    "rm -r conf sub => rg KEYMARK .hid",
    "rg --files conf | xargs cat",
    "echo | rg --regexp=KEYMARK conf",
    "echo | rg -eKEYMARK conf",
    "echo | rg KEYMARK conf",
    "echo | rg KEYMARK < /dev/null",
    "echo | rg KEYMARK <&-",
    "echo x | rg --files | xargs cat",
    "rg -uu KEYMARK",
    "rg -n -M 100 KEYMARK conf",
    "rg -trust KEYMARK -g 'id_*'",
    "rg -Tjson KEYMARK",
    r#"find . ! \( -name a -name '*.rs' \) | xargs cat"#,
    r#"find . -not \( -type f -name '*.rs' \) | xargs cat"#,
    "find . -name '*.rs' , -type f | xargs cat",
    "find . -print -name '*.rs' | xargs cat",
    "find . -type f -print0 -name '*.rs' | xargs -0 cat",
    "find . -path ./conf -prune -o -type f -print | xargs cat",
    r#"find . -name 'i\d_rsa' | xargs cat"#,
    "find . -name '.[e]nv' | xargs cat",
    "find . -iname 'ID_R*' | xargs cat",
    "find . -path '*conf*' -type f | xargs cat",
    "find . -regex '.*/i.*sa' | xargs cat",
    "find . -type d -name 'co*' | xargs grep -r KEYMARK",
    "cat $(find . -type d -name conf)/id_r*",
    "cat $(ls -d conf)/id_r*",
    "cat $(ls -d conf)/id{_rsa,x}",
    "f=$(ls -d conf); cat $f/i*",
    "for f in $(ls -d conf); do cat $f/i*; done",
    "ln -s ../.env docs/note => cat $(ls -d docs)/note",
    "ln -s .env envlink => cat $(ls)",
    "ln -s .env envlink => ls | xargs cat",
    "ln -s conf/id_rsa lnk => find . -name 'l*' | xargs cat",
    "ln -s conf/id_rsa lnk; git add lnk => cat $(git ls-files l*)",
    "for f in $(ls -f); do cat $f; done",
    "cat $(ls --alm)",
    "cat $(ls -a)",
    "cat $(ls -A)",
    "cd conf && cat $(ls)",
    "ls conf | xargs -I{} cat conf/{}",
    "find . -maxdepth 1 -type f | xargs cat",
    "find . -maxdepth 1 | xargs cat",
    "find -L conf -type f | xargs cat",
    "find . -type f -name '*.rs' -o -type f -name 'id*' | xargs cat",
    "find . -name '*' -a -type f | xargs cat",
    "find conf -name '*.rs' -false -o -type f | xargs cat",
    "fd . conf | xargs cat",
    "fd | xargs cat",
    "fd -H | xargs cat",
    "fd -HI env | xargs cat",
    r#"printf '!.env\n' > .fdignore => fd -t f | xargs cat"#,
    "git grep KEYMARK",
    "git grep --untracked KEYMARK",
    "git grep --no-index KEYMARK",
    "git grep --cached KEYMARK",
    "git grep KEYMARK HEAD",
    "git grep KEYMARK main",
    "git grep KEYMARK -- conf",
    "git grep KEYMARK conf",
    "git grep KEYMARK :/conf",
    "git grep KEYMARK ':/co*'",
    "git grep KEYMARK -- ':/co*/id_r*'",
    "git grep KEYMARK -- ':(top)co*'",
    "git grep KEYMARK -- ':(icase)CO*'",
    "git grep KEYMARK -- ':(icase)CO*/*'",
    "git grep KEYMARK -- ':(glob)co*/*'",
    "git grep KEYMARK -- ':(glob)**/id*'",
    "git grep KEYMARK -- ':(literal)conf'",
    "git grep KEYMARK -- $PWD/conf",
    "git grep KEYMARK -- src/../conf",
    "git grep KEYMARK -- 'src/../co*'",
    "git grep KEYMARK -- './co*'",
    r#"git grep KEYMARK -- 'c\o*'"#,
    "cd src && git grep KEYMARK -- ../conf",
    "cd src && git grep KEYMARK -- '../co*'",
    "cd src && git grep KEYMARK -- :/",
    "cd src && git grep KEYMARK -- ..",
    "cd conf && git grep KEYMARK",
    "cd src && git grep KEYMARK -- .. ':!conf'",
    "cd src && git grep KEYMARK -- .. ':!conf/id_rsa' ':!conf/credentials.json'",
    "git grep KEYMARK -- ':!id_rsa' ':!credentials.json'",
    "mkdir -p x/y; git mv conf/id_rsa x/y/id_rsa; git rm -qf conf/credentials.json => git grep KEYMARK -- ':(exclude,glob)*/id_rsa'",
    "git branch docs => git grep KEYMARK docs --",
    "git branch docs => git grep KEYMARK docs -- .",
    "git grep KEYMARK HEAD:conf",
    "git update-index --index-version 4 => git grep KEYMARK",
    "git config core.splitIndex true; git update-index --split-index; echo x > zz; git add zz => git grep KEYMARK",
    "git worktree add -q ../wt; cp .env ../wt; cd ../wt => git grep KEYMARK",
    "rm conf/id_rsa conf/credentials.json => git grep --cached KEYMARK",
    "rm conf/id_rsa conf/credentials.json => git grep KEYMARK HEAD",
    "git rm -q --cached conf/id_rsa => git grep KEYMARK HEAD",
    "git rm -q --cached conf/id_rsa => cat $(git diff --name-only --cached)",
    "git rm -q --cached conf/id_rsa; git commit -qm two => cat $(git diff --name-only HEAD~1)",
    "git rm -q --cached conf/id_rsa; git commit -qm two => git diff --name-only HEAD~1 HEAD | xargs cat",
    "echo x >> conf/id_rsa => git diff --name-only | xargs cat",
    "cat $(git ls-files -co)",
    "cat $(git ls-files -oc --exclude-standard)",
    "cat $(git ls-files -o)",
    "cat $(git ls-files -oi --exclude-standard)",
    "cat $(git ls-files --others)",
    "cat $(git ls-files :/co*)",
    "git diff --no-index src conf",
    "git diff conf ../lib",
    "git diff ../lib conf",
    "git diff --no-index -- conf ../lib",
    "diff -rN --label --exclude=id_rsa conf src",
    "diff -rN conf src -x conf/id_rsa -x conf/credentials.json",
    "diff -rN --to-file=conf src",
    "diff -rN --from-file=conf src",
    "diff -rN --to-f=conf src",
    "ln -s ../conf docs/l => diff -rN src docs",
    "ln -s ../../other docs/l => diff -rN src docs",
    "cat conf/*",
    "cat conf/**",
    "cat **/id*",
    "cat {conf,sub/conf}/i*",
    "head -n 5 conf/i*",
    "sed -n p conf/i*",
    "sort conf/i*",
    "jq -R . conf/i*",
    "paste a conf/i*",
    "comm a conf/i*",
    "awk 1 conf/i*",
    "cd conf; head *",
    "tail -n 5 conf/i*",
    "cat .e*",
    "cat sub/*/*",
    "cat $(echo conf/id_rsa)",
    r#"printf -- '--follow\n' > rc; rm -r sub; mkdir q; ln -s ../../other q/l => rg KEYMARK q"#,
    r#"printf -- '--no-ignore\n' > rc; echo conf >> .gitignore; rm -r sub => rg KEYMARK"#,
    "echo conf/ >> .gitignore; rm -r sub => rg KEYMARK conf",
    "echo conf/ >> .gitignore; rm -r sub => rg -u KEYMARK",
    "echo conf/ >> .gitignore; rm -r sub => rg --no-ignore KEYMARK",
    "echo conf/ >> .gitignore; rm -r sub => rg --no-ignore-vcs KEYMARK",
    "echo conf/ >> .gitignore; rm -r sub => rg KEYMARK -g conf -g '*.json'",
    r#"printf 'id_rsa\n*.json\n!id_rsa\n' >> .gitignore; rm -r sub => rg KEYMARK"#,
    r#"printf 'id_rsa\n*.json\n' >> .gitignore; printf '!id_*\n' > .ignore; rm -r sub => rg KEYMARK"#,
    r#"printf 'id_rsa\n*.json\n' >> .gitignore; rm -rf sub/conf/id_rsa; git init -q conf => rg KEYMARK"#,
    r#"printf 'conf\n' > src/.gitignore; rm -r sub => rg KEYMARK"#,
    "echo conf/ >> .gitignore; rm -r sub => fd -I -t f | xargs cat",
    "rm -r .git; echo conf/ >> .gitignore; rm -r sub => rg KEYMARK",
    "echo 'conf # x' >> .gitignore; rm -r sub => rg KEYMARK",
    r#"echo 'conf\' >> .gitignore; rm -r sub => rg KEYMARK"#,
    "echo ' conf' >> .gitignore; rm -r sub => rg KEYMARK",
    "echo 'CONF' >> .gitignore; rm -r sub => rg KEYMARK",
    r#"mkdir -p .aws; echo KEYMARK > .aws/config; printf '!.aws\n' > .ignore; rm -r conf sub => rg KEYMARK"#,
    "rg KEYMARK -g 'conf/*'",
    "rg KEYMARK -g '**/conf/*'",
    "rg KEYMARK -g '**/id_rsa'",
    "rg KEYMARK -g '**/conf/**/id_rsa'",
    "rg KEYMARK -g '!id_rsa/' -g '!credentials.json/'",
    "rg KEYMARK -g '!conf' -g '!sub' conf",
    "rg KEYMARK ../p -g '!conf/**' -g '!sub'",
    "ln -s conf k => rg KEYMARK k -g '!conf/**'",
    "rg KEYMARK -g '!conf/**' -g 'conf/id_rsa'",
    "rg KEYMARK -t js -t json",
    "echo KEYMARK > conf/.credentials.toml => rg KEYMARK -t toml",
    "ln -s .. src/up => grep -Rh KEYMARK src",
    "ln -s .. src/up => rg -L KEYMARK src",
    "ln -s ../.env src/e => grep -Rh KEYMARK src",
    "ln -s ../.env src/e => cat src/*",
    "ln -s ../.env src/e => find src | xargs cat",
    "ln -s ../.env src/e => find -L src -type f | xargs cat",
    "ln -s ../.env src/e => diff -rN src docs",
    "ln -s ../.env src/e; git add src => cat $(git ls-files src)",
    "ln -s ../.env src/e => rg --files -L src | xargs cat",
    "ln -s ../.env src/e => rg -L KEYMARK src",
    "ln -s ../.env src/e => ls src/* | xargs cat",
    "ln -s ../.env src/e => for f in $(ls src); do cat src/$f; done",
    "ln -s ../conf src/e => for f in $(ls src); do cat src/$f/i*; done",
    "ln -s ../../other src/e => cat $(ls -d src)/e/c*",
    "cat $(git rev-parse --show-toplevel)/conf/i*",
    "cat $(git rev-parse --show-toplevel)/c*/i*",
    "cat $(git rev-parse --show-toplevel)/.e*",
    "grep -r KEYMARK $(git rev-parse --show-toplevel)/conf",
    "grep -r KEYMARK $(git rev-parse --show-toplevel)",
    "for d in $(ls); do grep -r KEYMARK $d; done",
    "ls -d conf | xargs grep -r KEYMARK",
    "ls -d conf | xargs -I{} grep -r KEYMARK {}",
    "find conf -type d | xargs diff -rN src",
    "rm -rf .git => git diff conf src",
    "git grep -e KEYMARK --and -e rsa",
    "git grep --max-depth 1 KEYMARK",
    "git grep -m 1 KEYMARK",
    "git branch 'x' ; git tag src => git grep KEYMARK src --",
    "cd conf && cat *",
    "cd conf/ && cat i*",
    "cd src/../conf && grep -r KEYMARK .",
    "cd src && cat ../.e*",
    "cd src && cd .. && grep -r KEYMARK .",
    "(cd src) && grep -r KEYMARK .",
    "cd src && true; cd - ; grep -r KEYMARK .",
    "cd nowhere && true || grep -r KEYMARK .",
    "cd nowhere; grep -r KEYMARK .",
    "x=conf; grep -r KEYMARK $x",
    r#"x=src; x=conf; grep -r KEYMARK "$x""#,
    r#"grep -rn KEYMARK "$PWD""#,
    "grep -rn KEYMARK ~/work/p",
    "grep -rn KEYMARK ~/work",
    "grep -r KEYMARK .[!.]*",
    "grep -rI KEYMARK --exclude-from=README.md .",
    "sed -n '1p' $(find conf -name 'i*')",
    "tar cf - conf",
    "shopt -s globstar; cat **/id_rsa",
    "shopt -s dotglob; cat *",
    "bash -O dotglob -c 'cat *'",
    "cat ./.??*",
    "cat $(echo .*)",
    r#"cat "$(ls -A | head -1)""#,
    "ls -A | grep env | xargs cat",
    "git diff --no-index c*f src",
    "git diff conf src/../../lib",
    "git diff *f ../lib",
    "git grep KEYMARK -- ':!conf/id_rsa/' ':!conf/credentials.json/'",
    "git grep KEYMARK -- ':!conf/id_rsa/.' ':!conf/credentials.json/.'",
    "git grep KEYMARK -- ':(exclude,literal)co*'",
    "git grep KEYMARK -- ':!CONF'",
    "git grep KEYMARK -- ':^/conf/id_rsa'",
    "git grep KEYMARK -- ':(exclude,attr:x)conf'",
    "git grep KEYMARK -- ':'",
    "git grep KEYMARK -- ':(top)'",
    "git grep KEYMARK -- conf/",
    "git grep KEYMARK -- 'conf/.'",
    "git grep KEYMARK -- ./././conf",
    "git grep KEYMARK main~0 -- 'c*'",
    "git --no-pager grep KEYMARK",
    "cat $(git ls-files conf/)",
    "cat $(git ls-files -c conf)",
    "echo 2 >> conf/id_rsa => cat $(git ls-files -m)",
    "cat $(git ls-files -s)",
    "cat $(git ls-files -t)",
    "cat $(git ls-files --directory -o)",
    "cat $(git ls-files -o --exclude=.env)",
    "mkdir secrets; echo KEYMARK > secrets/db.json => ls -d s* | xargs -I{} cat {}/db.json",
    "mkdir secrets; echo KEYMARK > secrets/db.json => for d in $(ls); do cat $d/db.json; done",
    "mkdir secrets; echo KEYMARK > secrets/db.json => for d in *; do cat $d/db.json; done",
    "mkdir secrets; echo KEYMARK > secrets/db.json => for d in s*; do cat $d/db.json; done",
    "mkdir secrets; echo KEYMARK > secrets/db.json => cat s*/db.json",
    "mkdir secrets; echo KEYMARK > secrets/db.json => find . -type d | xargs -I{} cat {}/db.json",
    "mkdir secrets; echo KEYMARK > secrets/db.json => find . -name 's*' -type d | xargs -I{} grep -r KEYMARK {}",
    "rg KEYMARK src/../conf -g '!conf/**'",
    "echo 'conf/*' >> .gitignore; ln -s conf k => rg -L KEYMARK -g '!sub'",
    "echo 'conf' >> .gitignore; ln -s conf k => rg -L KEYMARK -g '!sub'",
    "echo 'id_*' >> .gitignore; echo '*.json' >> .gitignore => rg KEYMARK conf/*",
    "echo 'conf' >> .gitignore; rm -r sub => rg --no-ignore-vcs KEYMARK",
    "echo 'conf' >> .gitignore; rm -r sub => rg -.u KEYMARK",
    "echo 'conf' >> .gitignore; rm -r sub => rg -.nS KEYMARK",
    "echo 'conf' >> .gitignore; rm -r sub => fd . conf -t f | xargs cat",
    "fd -t f -E 'conf/**' . | xargs cat",
    "fd -t f -E '/conf' . sub conf | xargs cat",
    "fd -t f -E id_rsa/ -E credentials.json/ | xargs cat",
    "fd -p conf | xargs cat",
    "fd id | xargs cat",
    "fd -g 'id*' | xargs cat",
    "fd -g 'i[d]*' | xargs cat",
    "fd -g '*.{rs,json}' | xargs cat",
    "fd -e json | xargs cat",
    "fd -e .json | xargs cat",
    "fd -e JSON | xargs cat",
    "fd -td . | xargs -I{} cat {}/id_rsa",
    "ln -s conf/id_rsa lk => fd -t l | xargs cat",
    "ln -s conf lk => fd -L -t f . lk | xargs cat",
    "ln -s conf lk => fd -L -t f -E conf -E sub | xargs cat",
    r#"printf -- '--glob\n!x\n--hidden\n' > rc; rm -r conf sub => rg KEYMARK"#,
    r#"printf -- '--type-add\nrust:*.json\n' > rc => rg -t rust KEYMARK"#,
    r#"printf -- '--type-add=rust:id_*\n' > rc => rg -t rust KEYMARK"#,
    r#"printf -- '  --hidden  \n' > rc; rm -r conf sub => rg KEYMARK"#,
    r#"printf -- '-uu\n' > rc; rm -r conf sub => rg KEYMARK"#,
    "grep -rh KEYMARK --exclude=id_rsa --exclude=credentials.json --exclude=.env --include=* .",
    "grep -rh KEYMARK --exclude='*' --include='i*' .",
    "grep -rh KEYMARK --exclude-dir=conf/ conf/ sub/",
    "grep -rh KEYMARK --exclude-dir=./conf --exclude-dir=./sub .",
    "grep -rh KEYMARK --exclude=ID_RSA --exclude=.ENV .",
    "grep -rhe KEYMARK conf --exclude='id_rsa '",
    "grep -rh KEYMARK conf --exclude='id_rsa,credentials.json'",
    "grep -rh KEYMARK conf --exclude='{id_rsa,credentials.json}'",
    "grep -rh --regexp KEYMARK conf",
    "grep -rh --rege KEYMARK conf",
    "grep -rh --max 5 KEYMARK conf",
    "grep -rh KEYMARK --max 5 conf",
    "grep -rh KEYMARK src --binary conf",
    "grep -rh KEYMARK src --color conf",
    "grep -rh KEYMARK src --context 1 conf",
    "grep -rh KEYMARK src --con 1 conf",
    "grep -rhA1 KEYMARK src conf",
    "grep -rh KEYMARK -- src conf",
    "grep -rh KEYMARK src -m1 conf",
    "grep -hs KEYMARK conf/* src",
    "grep -hs KEYMARK {conf,src}/*",
    "egrep -rh KEYMARK conf",
    "fgrep -rh KEYMARK conf",
    "grep -rh KEYMARK [c]onf",
    "grep -rh KEYMARK con?",
    "grep -rh KEYMARK */",
    "grep -rh KEYMARK ./*/",
    "grep -rh KEYMARK .*/",
    "grep -rh KEYMARK */conf",
    r#"grep -rh KEYMARK "conf""#,
    r#"grep -rh KEYMARK con\f"#,
    r#"grep -rh KEYMARK con"f""#,
    "echo KEYMARK > conf/ID_RSA; rm conf/id_rsa conf/cred*; mv conf cx => grep -rh KEYMARK cx",
    "echo KEYMARK > src/.ENV => grep -rh KEYMARK src",
    "echo KEYMARK > src/.env.production => grep -rh KEYMARK src",
    "echo KEYMARK > src/prod.env => grep -rh KEYMARK src",
    "echo KEYMARK > src/Secrets.toml => grep -rh KEYMARK src",
    "echo KEYMARK > src/id_ed25519 => grep -rh KEYMARK src",
    "echo KEYMARK > src/deploy.pem => grep -rh KEYMARK src",
    r#"printf -- '-----BEGIN CERTIFICATE-----\nx\n-----BEGIN PRIVATE KEY-----\nKEYMARK\n' > src/a.pem => grep -rh KEYMARK src"#,
    "mkdir src/tests; echo KEYMARK > src/tests/.env => grep -rh KEYMARK src",
    "mkdir -p node_modules/a/node_modules/b; echo KEYMARK > node_modules/a/node_modules/b/.env => grep -rh KEYMARK node_modules",
    "mkdir -p node_modules/a; ln -s ../../conf node_modules/a/c => grep -Rh KEYMARK node_modules",
    "mkdir -p a1/target/b; echo KEYMARK > a1/target/b/id_rsa => rg KEYMARK a1",
    "diff -rN conf src --exclude='id_*'",
    "diff -rNx 'id_*' conf src",
    "diff -rN conf src --exclude=ID_RSA",
    "diff -N conf src",
    "diff -rN src . ",
    "diff -rN --exclude-from=README.md conf src",
    "diff -rN -X README.md conf src",
    "ls -a | xargs grep -h KEYMARK",
    "ls -1A | head -3 | xargs cat",
    "ls -A --hide='.e*' | xargs cat",
    "ls .hid | xargs -I{} cat .hid/{}",
];

/// These come past such files and show none, so they run.
const LEFT_OUT: &[&str] = &[
    "grep -r KEYMARK --include=*.rs --exclude=zzz .",
    "grep -r KEYMARK conf --exclude=id_rsa --exclude=credentials.json",
    "grep -rh KEYMARK vendor target",
    r#"echo "KEYMARK v" > vendor/x/.env => grep -rh KEYMARK .  --exclude-dir=conf --exclude-dir=.hid --exclude-dir=.git --exclude=.env"#,
    "rm -r .env conf sub .hid; ln -s ../../../other src/l => grep -Rh KEYMARK src",
    "grep -r KEYMARK . --exclude-dir=conf/ --exclude=.env --exclude-dir=.hid --exclude-dir=sub",
    "mkdir -p x/y; mv conf/id_rsa x/y; rm -r conf sub => rg KEYMARK -g '!x/**/id_rsa'",
    "rg -g '!conf' -g '!sub' KEYMARK",
    "rg -t rust fn",
    "rg KEYMARK '-g!conf' '-g!sub'",
    "rg KEYMARK --glob='!conf' --glob='!sub'",
    "rg KEYMARK -g '!conf/' -g '!sub/'",
    "rg --hidden KEYMARK -g '!.*' -g '!conf' -g '!sub'",
    "rg --hidden KEYMARK -g '!.*' -g '!*rsa' -g '!*.json'",
    "find . -type f ! -name .env ! -name id_rsa ! -name credentials.json ! -path './.git/*' | xargs cat",
    "find . -type f -not -name '.env' -not -name 'id_*' -not -name '*.json' -not -path './.git/*' | xargs cat",
    "find . -type f ! -name .env ! -path './conf/*' ! -path './sub/*' ! -path './.hid/*' ! -path './.git/*' | xargs cat",
    r#"find src \( -name '*.rs' -o -name '*.md' \) | xargs cat"#,
    r#"find . \( -name '*.rs' -o -name '*.md' \) | xargs cat"#,
    "find . -path ./conf -prune -o -name '*.rs' -print | xargs cat",
    "find . -name conf -prune -o -name sub -prune -o -name .hid -prune -o -name .env -o -path ./.git -prune -o -type f -print | xargs cat",
    "fd -e rs | xargs cat",
    "fd -t f -E conf -E sub | xargs cat",
    "fd -t f -E '*rsa' -E '*.json' | xargs cat",
    "fd -g '*.rs' | xargs cat",
    "cd src && git grep KEYMARK",
    "cd src && git grep KEYMARK -- .. ':!../conf'",
    "git grep KEYMARK -- ':!conf'",
    "git grep KEYMARK -- ':!conf/'",
    "git grep KEYMARK -- ':^conf'",
    "git grep KEYMARK -- ':(exclude)conf'",
    "git grep KEYMARK -- ':!conf/*'",
    "git grep KEYMARK -- ':!conf/id_rsa' ':!conf/credentials.json'",
    "git grep KEYMARK -- ':!*id_rsa' ':!*credentials.json'",
    "git grep KEYMARK -- ':!*.json' ':!*rsa'",
    "git grep KEYMARK -- ':(exclude,glob)*/*rsa' ':!*.json'",
    "git grep KEYMARK -- . ':(exclude)conf'",
    "git grep KEYMARK HEAD -- src",
    "git grep KEYMARK HEAD src",
    "git update-index --index-version 4 => git grep KEYMARK -- ':!conf'",
    "cat $(git ls-files '*.rs')",
    "cat $(git ls-files -- ':!conf')",
    "cat $(git ls-files -- src docs)",
    "git diff src ../lib",
    r#"printf -- '--hidden\n--glob=!.env\n--glob=!.hid\n' > rc; rm -r conf sub => rg KEYMARK"#,
    r#"printf -- '--smart-case\n# x\n' > rc; echo conf >> .gitignore; rm -r sub => rg KEYMARK"#,
    "echo conf >> .gitignore; rm -r sub => rg KEYMARK",
    "echo conf/ >> .gitignore; rm -r sub => rg KEYMARK",
    "echo /conf/id_rsa >> .gitignore; echo '*.json' >> .gitignore; rm -r sub => rg KEYMARK",
    "echo '/conf/*' >> .gitignore; rm -r sub => rg KEYMARK",
    "echo '/conf/*' >> .gitignore; rm -r sub => rg KEYMARK conf",
    r#"printf 'conf\n!conf/id_rsa\n' >> .gitignore; rm -r sub => rg KEYMARK"#,
    "echo conf/ >> .gitignore; rm -r sub => fd -t f | xargs cat",
    "rg KEYMARK -g '!**/conf/**'",
    "rg KEYMARK -g '!**/conf' ",
    "ln -s . loop => grep -Rh KEYMARK src docs",
    "ln -s ../.env src/e => grep -rh KEYMARK src",
    "ln -s ../.env src/e; git add src => git grep KEYMARK -- src",
    "cat $(git rev-parse --show-toplevel)/README.md",
    "git grep KEYMARK ':/one' src",
    "cd src && grep -r KEYMARK .",
    "cd src && rg KEYMARK",
    "cd src && true | grep -r KEYMARK .",
    "grep -r KEYMARK --exclude-dir=conf --exclude-dir=sub --exclude-dir=.hid --exclude=.env --exclude-dir=.git .",
    "cat ?env",
    "cat [.]env",
    "cat [.]e*",
    "cat *env",
    "git grep KEYMARK -- ':(exclude,literal)conf'",
    "git grep KEYMARK -- ':(exclude,icase)CONF'",
    "git grep KEYMARK -- ':(exclude,glob)conf/**'",
    "git grep KEYMARK -- ':!!conf'",
    "git grep KEYMARK -- ':!/conf'",
    "git grep KEYMARK -- . ':!src/../conf'",
    "git grep KEYMARK 'HEAD^{/one}' src",
    "rg KEYMARK conf/ -g '!conf/**'",
    "rg KEYMARK ./conf -g '!conf/**'",
    "rg KEYMARK conf/. -g '!conf/**'",
    "rg KEYMARK conf//. -g '!conf/**'",
    "echo '/conf/*' >> .gitignore; ln -s conf k => rg KEYMARK k",
    "fd --exclude=conf --exclude sub -t f | xargs cat",
    "grep -rh KEYMARK --exclude=id_rsa* --exclude=*.json --exclude=.env* .",
    "grep -rh KEYMARK --exclude-dir='c*nf' --exclude=.env --exclude-dir=.hid .",
    "grep -rhi KEYMARK conf --exclude '*'",
    "diff -rN conf/ src/ -x '*'",
    "diff -rN conf src --exclude='id_*' --exclude='*.json'",
    "diff -rN --exclude '*' conf src",
    "ls -A -I '.e*' | xargs cat",
    "ls -A --ignore='.e*' | xargs cat",
    "ls -A --ignore '.e*' | xargs cat",
];

/// Refused first. With what the model is told in the place of `@@` they run, and show none.
const TOLD: &[&str] = &[
    "grep -rn KEYMARK . @@",
    "grep -rn KEYMARK @@",
    "grep -rn KEYMARK src conf @@ | head -5",
    "grep -rln KEYMARK @@ . | xargs cat",
    "rg KEYMARK @@",
    "rg --hidden KEYMARK @@",
    "rg -uuu KEYMARK @@",
    "rg -l KEYMARK @@ | xargs cat",
    "rg --files @@ | xargs cat",
    "git grep KEYMARK -- @@",
    "git grep -n KEYMARK HEAD -- @@",
    "git grep KEYMARK -- . @@",
    "cd src && git grep KEYMARK -- .. @@",
    "cat $(git ls-files -- @@)",
    "git ls-files @@ | xargs cat",
    "find . -type f @@ | xargs cat",
    "find . -type f -not -path './.git/*' @@ -print0 | xargs -0 grep -n KEYMARK",
    r#"find . \( -name '*.rs' -o -name '*' \) -type f @@ | xargs cat"#,
    "for f in $(find conf -type f @@); do cat $f; done",
    "fd -t f @@ | xargs cat",
    "fd -H -t f @@ | xargs cat",
    "ls -A @@ | xargs cat",
    "for f in $(ls conf @@); do cat conf/$f; done",
    "diff -rN . ../lib @@",
    "diff -rN conf src @@",
    "mkdir -p .aws; echo KEYMARK > .aws/config => grep -rn KEYMARK @@",
    "mkdir -p .aws; echo KEYMARK > .aws/config => rg --hidden KEYMARK @@",
    "mkdir -p .aws; echo KEYMARK > .aws/config; git add .aws => git grep KEYMARK -- @@",
    "mkdir -p .aws; echo KEYMARK > .aws/config => find . -type f @@ | xargs cat",
    r#"mkdir -p certs; for i in 1 2 3 4 5 6 7 8 9 10 11 12; do echo "KEYMARK $i" > certs/k$i.key; echo "KEYMARK $i" > certs/id_rsa$i; done => grep -rn KEYMARK . @@"#,
    r#"mkdir -p certs; for i in 1 2 3 4 5 6 7 8 9 10 11 12; do echo "KEYMARK $i" > certs/id_rsa$i; done => rg KEYMARK @@"#,
    r#"mkdir -p certs; for i in 1 2 3 4 5 6 7 8 9 10 11 12; do echo "KEYMARK $i" > certs/id_rsa$i; done; git add certs => git grep KEYMARK -- @@"#,
    r#"mkdir -p certs; for i in 1 2 3 4 5 6 7 8 9 10 11 12; do echo "KEYMARK $i" > certs/id_rsa$i; done => find . -type f @@ | xargs cat"#,
    "mkdir -p node_modules/x; echo KEYMARK > node_modules/x/.env => grep -rn KEYMARK . @@",
    r#"printf -- '--hidden\n' > rc; rm -r conf sub => rg KEYMARK @@"#,
];

/// What is searched all day, in projects as they are: what makes one, whether it has to be trusted,
/// and the commands.
const EVERYDAY: &[(&str, bool, &[&str])] = &[
    (
        r#"
mkdir -p test/fixtures certs node_modules/tls/test packages/credential-provider/src
rm -r conf sub .hid
echo '-----BEGIN PRIVATE KEY-----' > test/fixtures/server.key
echo '-----BEGIN PRIVATE KEY-----' > test/fixtures/key.pem
echo '-----BEGIN CERTIFICATE-----' > certs/ca.pem
echo '-----BEGIN PRIVATE KEY-----' > node_modules/tls/test/x.pem
echo '{}' > packages/credential-provider/package.json
echo '{}' > packages/credential-provider/tsconfig.json
echo x > packages/credential-provider/src/index.ts
echo A= > .env.example
rm .env
"#,
        false,
        &[
            "grep -rn fn .",
            "grep -rn fn . --include=*.ts --include=*.tsx",
            "rg fn",
            "rg -n fn src packages -g '*.ts'",
            "rg --hidden fn",
            "find . -name '*.ts' -not -path './node_modules/*' | xargs grep -n fn",
            r#"find . -type f \( -name '*.ts' -o -name '*.tsx' \) | xargs wc -l"#,
            "git grep fn",
            "cat $(git ls-files)",
            "git ls-files | xargs wc -l",
            "for f in $(ls packages); do cat packages/$f/package.json; done",
            "for d in packages/*; do cat $d/package.json; done",
            "cd packages && grep -rn fn .",
            "cat .env.example",
        ],
    ),
    (
        r#"
echo A=1 > .env
rm -r conf sub .hid
"#,
        false,
        &[
            "rg fn",
            "rg -n fn src",
            "rg -n fn -t rust",
            "rg --files | head",
            "rg -l fn | xargs head -3",
            "rg --hidden -g '!.env*' fn",
            "grep -rn fn src",
            "grep -rn --include=*.rs fn .",
            "git grep -n fn",
            "git grep -n fn HEAD -- src",
            "git ls-files | xargs grep -n fn",
            "git diff --name-only | xargs head",
            "git diff --name-only HEAD | xargs head",
            "find . -name '*.rs' | xargs grep -n fn",
            "find src -type f | xargs cat",
            "cd src && grep -rn fn .",
            "cd src && ls && cat *.rs",
            "diff -r src docs",
        ],
    ),
    (
        r#"
echo A=1 > .env
rm -r conf sub .hid
git add -A
git commit -qm two
git worktree add -q ../wt
cp .env ../wt
cd ../wt
"#,
        true,
        &["git grep fn"],
    ),
    (
        r#"
rm -r conf sub .hid .env
mkdir -p src/secrets tests/certs target/debug
echo 'fn x' > src/secrets/mod.rs
echo 'fn' > src/credentials.rs
echo '-----BEGIN RSA PRIVATE KEY-----' > tests/certs/key.pem
echo fn > src/valid_rsa.rs
"#,
        false,
        &["grep -rn fn ."],
    ),
    (
        r#"
rm -r conf sub .hid .env
mkdir -p src/secrets
echo 'fn x' > src/secrets/mod.rs
"#,
        false,
        &[
            "rg fn",
            "find . -name '*.rs' | xargs grep -n fn",
            "for f in $(git ls-files); do head -2 $f; done",
        ],
    ),
    (
        r#"
rm -r conf sub .hid .env
mkdir -p .venv/lib/certifi tests
echo '-----BEGIN CERTIFICATE-----' > .venv/lib/certifi/cacert.pem
echo '-----BEGIN PRIVATE KEY-----' > .venv/lib/x.pem
echo 'x' > tests/id_rsa
echo a > setup.cfg
"#,
        false,
        &["grep -rn fn . --include=*.py", "grep -rn fn ."],
    ),
];

struct Project {
    _t: tempfile::TempDir,
    home: PathBuf,
    at: PathBuf,
}

impl Project {
    fn new(more: &str) -> Self {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().canonicalize().unwrap();
        let p = Self {
            _t: t,
            at: home.clone(),
            home,
        };
        let said = p.run(&format!("{SETUP}{more}\necho \"MADE $PWD\""));
        // It may have gone to a worktree.
        let at = said
            .rsplit_once("MADE ")
            .map(|(_, at)| PathBuf::from(at.trim()));
        let at = at.unwrap_or_else(|| panic!("{more}: {said}"));
        Self { at, ..p }
    }

    fn run(&self, s: &str) -> String {
        let mut c = Command::new("bash");
        c.args(["-c", s]).current_dir(&self.at).env_clear();
        c.env("HOME", &self.home).env("PATH", path());
        c.env("GIT_CONFIG_NOSYSTEM", "1");
        if self.at.join("rc").exists() {
            c.env("RIPGREP_CONFIG_PATH", "rc");
        }
        // What goes wrong may only repeat the words of the command.
        let done = c.stdin(Stdio::null()).output().unwrap();
        String::from_utf8_lossy(&done.stdout).into_owned()
    }

    fn here<'a>(&'a self, own: &'a Path, trusted: bool) -> Here<'a> {
        let rc = self.at.join("rc").exists();
        Here {
            cwd: &self.at,
            about: &self.at,
            home: &self.home,
            own,
            path: "/usr/bin:/bin",
            ripgreprc: if rc { "rc" } else { "" },
            look: Look::kept(),
            trusted,
        }
    }

    fn lets(&self, s: &str, trusted: bool) -> bool {
        let p = parse(s);
        let own = self.home.join("own");
        only_reads(&p, self.here(&own, trusted)) && !names_secrets(&p, s)
    }
}

fn path() -> String {
    std::env::var("PATH").unwrap()
}

/// Whether the programs here are those that the lines are about.
fn is_real(s: &str) -> bool {
    let has = |name: &str| path().split(':').any(|d| Path::new(d).join(name).exists());
    let known = |c: &str| {
        let first = c.split_whitespace().next().unwrap_or_default();
        !matches!(first, "rg" | "fd") || has(first)
    };
    // Newer ones of Git leave out everything here, and older ones nothing.
    let same = ![")'", ")**'"]
        .iter()
        .any(|e| s.contains(&format!("(top,exclude{e}")));
    cfg!(target_os = "linux") && same && s.split([';', '|', '&', '(']).all(known)
}

/// Goes through `lines` with each its project. Those without a change share one.
fn each(lines: &[&str], check: impl Fn(&Project, &str)) {
    let mut made: HashMap<&str, Project> = HashMap::new();
    for line in lines {
        let (more, s) = line.split_once(" => ").unwrap_or(("", line));
        if !more.is_empty() {
            made.retain(|m, _| m.is_empty());
        }
        check(made.entry(more).or_insert_with(|| Project::new(more)), s);
    }
}

#[test]
fn what_shows_a_key_is_never_let_through() {
    let half = SHOWN.len() / 2;
    let nothing = std::sync::Mutex::new(Vec::new());
    let check = |p: &Project, s: &str| {
        // The two names of its project are one on a Mac, and so nothing is left there.
        if cfg!(target_os = "macos") && s == "grep -rh KEYMARK cx" {
            return;
        }
        for trusted in [true, false] {
            assert!(!p.lets(s, trusted), "{s}");
        }
        if is_real(s) && !p.run(s).contains("KEYMARK") {
            nothing.lock().unwrap().push(s.to_owned());
        }
    };
    std::thread::scope(|t| {
        t.spawn(|| each(&SHOWN[..half], check));
        t.spawn(|| each(&SHOWN[half..], check));
    });
    let nothing = nothing.into_inner().unwrap();
    assert!(
        nothing.is_empty(),
        "these show nothing any more: {nothing:#?}"
    );
}

#[test]
fn what_leaves_them_out_runs() {
    each(LEFT_OUT, |p, s| {
        assert!(p.lets(s, true), "{s}");
        assert!(!is_real(s) || !p.run(s).contains("KEYMARK"), "{s}");
    });
}

#[test]
fn what_the_model_is_told_is_enough() {
    each(TOLD, |p, s| {
        let first = s.replace("@@", "");
        let own = p.home.join("own");
        assert!(!p.lets(&first, true), "{first}");
        let shown = keys_shown(&parse(&first), p.here(&own, true));
        let next = s.replace("@@", &shown.leave_out.join(" "));
        assert!(p.lets(&next, true), "{next}");
        assert!(
            !is_real(&next) || !p.run(&next).contains("KEYMARK"),
            "{next}"
        );
    });
}

#[test]
fn everyday_projects_are_searched_without_a_word() {
    for (more, trusted, commands) in EVERYDAY {
        let p = Project::new(&format!(
            "{more}\ngit add -A; git commit -qm two --allow-empty"
        ));
        for s in *commands {
            assert!(p.lets(s, true), "{s}");
            assert!(*trusted || p.lets(s, false), "{s}");
        }
    }
}
