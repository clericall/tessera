"""Publish the versioned Tessera guides to GitHub's separate wiki repository."""

import argparse
from pathlib import Path
import subprocess
import tempfile


PAGES = Path(__file__).resolve().parents[1] / "docs" / "wiki"
REPO = "https://github.com/clericall/tessera"


def export(dest):
    pages = sorted(PAGES.glob("*.md"))
    for page in pages:
        text = page.read_text(encoding="utf-8")
        for target in pages:
            text = text.replace(f"]({target.name})", f"]({REPO}/wiki/{target.stem})")
        (dest / page.name).write_text(text, encoding="utf-8")
    return [page.name for page in pages]


def publish(dest):
    names = export(dest)
    subprocess.run(["git", "add", "--", *names], cwd=dest, check=True)
    diff = subprocess.run(["git", "diff", "--cached", "--quiet"], cwd=dest)
    if diff.returncode == 0:
        print("The wiki is up to date.")
        return
    if diff.returncode != 1:
        diff.check_returncode()
    subprocess.run(["git", "commit", "-m", "Update Tessera guides"], cwd=dest, check=True)
    subprocess.run(["git", "push", "origin", "HEAD"], cwd=dest, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--initialize", type=Path, help="Seed a new wiki checkout from GitHub Actions")
    args = parser.parse_args()
    if args.initialize:
        dest = args.initialize
        home = dest / "Home.md"
        if ({item.name for item in dest.iterdir()} == {".git", "Home.md"}
                and not home.is_symlink() and home.read_text(encoding="utf-8").strip() == "Import Tessera"):
            publish(dest)
        else:
            print("Skipping import because the wiki already has content.")
        return
    with tempfile.TemporaryDirectory(prefix="tessera-wiki-") as temp:
        dest = Path(temp) / "wiki"
        subprocess.run(["git", "clone", f"{REPO}.wiki.git", str(dest)], check=True)
        publish(dest)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        if error.cmd[1] == "clone":
            raise SystemExit(f"Check Git access and create the first Home page at {REPO}/wiki if needed.")
        raise SystemExit(error.returncode)
