use super::*;

fn write(root: &Path, path: &str, text: &str) {
    let at = root.join(path);
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, text).unwrap();
}

/// What a name leads to, as `file:line`.
fn leads(v: &Value, path: &str, line: u32, col: u32) -> Option<(u64, Vec<String>)> {
    let rows = v["files"][path].as_array()?;
    let row = rows.iter().find(|r| r[0] == line && r[1] == col)?;
    let to = row[4].as_array()?.iter().map(|i| {
        let p = &v["places"][i.as_u64().unwrap() as usize];
        format!("{}:{}", p[0].as_str().unwrap(), p[1])
    });
    Some((row[3].as_u64()?, to.collect()))
}

#[test]
fn a_name_leads_to_its_definition_and_that_to_its_uses() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "Cargo.toml", "[package]\nname = \"shop\"\n");
    write(
        root,
        "src/lib.rs",
        "mod cart;\npub fn pay() -> u32 {\n    cart::total(2)\n}\n",
    );
    write(
        root,
        "src/cart.rs",
        "pub fn total(n: u32) -> u32 {\n    n + 1\n}\n",
    );
    let mut names = Names::default();
    let ask = |get: &str| {
        json!({
            "root": root, "get": get, "paths": ["src/lib.rs", "nowhere.rs", "../lib.rs"],
            "path": "src/cart.rs", "line": 1, "col": 7,
        })
    };
    let v = names.answer(ask("names"));
    let there = Some((0, vec!["src/cart.rs:1".to_owned()]));
    assert_eq!(leads(&v, "src/lib.rs", 3, 10), there, "{v}");
    assert_eq!(v["files"].as_object().unwrap().len(), 1);
    let v = names.answer(ask("uses"));
    assert_eq!(v["count"], 1);
    assert_eq!(v["uses"][0]["path"], "src/lib.rs");
    assert_eq!(v["uses"][0]["text"], "    cart::total(2)");

    // It is read again once a file is another.
    write(
        root,
        "src/cart.rs",
        "\n\npub fn total(n: u32) -> u32 {\n    n + 1\n}\n",
    );
    let v = names.answer(ask("names"));
    assert_eq!(leads(&v, "src/lib.rs", 3, 10).unwrap().1, ["src/cart.rs:3"]);

    // As it was before the change, with a file that wasn't there yet.
    let mut then = ask("names");
    then["over"] = json!({"src/cart.rs": null, "src/lib.rs": "fn total() {}\npub fn pay() {\n    total()\n}\n"});
    let v = names.answer(then);
    assert_eq!(leads(&v, "src/lib.rs", 3, 4).unwrap().1, ["src/lib.rs:1"]);
    assert_eq!(names.kept.len(), 2);
}

#[test]
fn tabs_count_as_they_show() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "go.mod", "module shop\n");
    write(
        root,
        "a.go",
        "package shop\n\nfunc total() int { return 1 }\n\nfunc pay() int {\n\tif true {\n\t\treturn total()\n\t}\n\treturn 0\n}\n",
    );
    let mut names = Names::default();
    let v = names.answer(json!({"root": root, "get": "names", "paths": ["a.go"]}));
    assert_eq!(leads(&v, "a.go", 7, 15).unwrap().1, ["a.go:3"], "{v}");
    let v = names.answer(json!({
        "root": root, "get": "uses", "path": "a.go", "line": 3, "col": 5,
    }));
    assert_eq!(v["uses"][0]["col"], 15);
    assert_eq!(v["uses"][0]["text"], "        return total()");
}

#[test]
fn other_languages_are_found_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "Cart.java",
        "public final class Cart {\n    // class Not here\n}\nclass Later;\n",
    );
    write(
        root,
        "cart.rb",
        "class Cart\n  def self.total(n)\n  end\nend\n",
    );
    write(root, "a.py", "def total():\n    pass\n");
    let v = Names::default().answer(json!({"root": root, "get": "symbols", "uh": false}));
    let all = v["symbols"].as_array().unwrap().iter();
    let mut all: Vec<_> = all
        .map(|s| {
            format!(
                "{} {}:{}",
                s["name"].as_str().unwrap(),
                s["file"].as_str().unwrap(),
                s["line"]
            )
        })
        .collect();
    all.sort();
    let want = [
        "Cart Cart.java:1",
        "Cart cart.rb:1",
        "total a.py:1",
        "total cart.rb:2",
    ];
    assert_eq!(all, want);
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_checkout_isnt_followed() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "out/secret.py", "def key():\n    pass\n");
    write(dir.path(), "in/a.py", "def a():\n    pass\n");
    std::os::unix::fs::symlink("../out/secret.py", dir.path().join("in/b.py")).unwrap();
    let mut names = Names::default();
    let root = dir.path().join("in");
    let v =
        names.answer(json!({"root": root, "get": "names", "paths": ["b.py", "../out/secret.py"]}));
    assert_eq!(v["files"], json!({}));
    let v = names.answer(json!({"root": root, "get": "symbols"}));
    assert_eq!(v["symbols"].as_array().unwrap().len(), 1);
}
