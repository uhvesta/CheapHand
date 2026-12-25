"""Writes the licenses of the crates that are built into a program to standard output.

usage: tools/licenses.py [TARGET_TRIPLE [PROGRAM]]
"""

import json
import pathlib
import subprocess
import sys

NAMES = ("license", "licence", "copying", "notice", "unlicense")


def linked(meta: dict, program: str) -> list[dict]:
    """The packages that end up in the program, without those that only build or test it."""
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    packages = {p["id"]: p for p in meta["packages"]}
    todo = [i for i, p in packages.items() if p["name"] == program and not p["source"]]
    seen = set(todo)
    while todo:
        for dep in nodes[todo.pop()]["deps"]:
            normal = any(k["kind"] is None for k in dep["dep_kinds"])
            macro = any("proc-macro" in t["kind"] for t in packages[dep["pkg"]]["targets"])
            if normal and not macro and dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                todo.append(dep["pkg"])
    return sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: p["name"])


def held(folder: pathlib.Path) -> list[pathlib.Path]:
    return [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.lower().startswith(NAMES)]


def main() -> None:
    command = ["cargo", "metadata", "--format-version=1", "--locked"]
    if len(sys.argv) > 1:
        command.append(f"--filter-platform={sys.argv[1]}")
    meta = json.loads(subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout)
    texts: dict[str, list[str]] = {}
    for p in linked(meta, sys.argv[2] if len(sys.argv) > 2 else "cheaphand"):
        name = f"{p['name']} {p['version']} ({p['license'] or 'see its license file'})"
        folder = pathlib.Path(p["manifest_path"]).parent
        files = held(folder)
        # A crate from a repository with several has its license at the top of that.
        while not files and p["source"].startswith("git+") and not (folder / ".git").exists() and folder != folder.parent:
            folder = folder.parent
            files = held(folder)
        if not files:
            texts.setdefault("Its package holds no license text; it names the license above.", []).append(name)
        for f in files:
            texts.setdefault(f.read_text(errors="replace").strip(), []).append(name)
    for text, names in texts.items():
        print("=" * 80)
        print("\n".join(dict.fromkeys(names)))
        print("=" * 80)
        print(f"\n{text}\n")


if __name__ == "__main__":
    main()
