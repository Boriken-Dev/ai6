#!/usr/bin/env python3
"""Find links to pages and anchors of the documentation site that nothing has any more.

    mkdocs build --strict -d SITE
    python3 tools/doc_anchors.py SITE [--before OLD_SITE]

Every tracked text file is read for Markdown links to a page of `docs/`, for the site's own
addresses and for pointers to a heading of a page by its name. With `--before`, an anchor the older build
had on a page and this one lacks is reported too: a bookmark of it would land at the top.
"""

import argparse
import html.parser
import pathlib
import posixpath
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TEXT = (".md", ".rs", ".dart", ".toml", ".cfg", ".yml", ".yaml", ".sh", ".ps1", ".py", ".txt")
MARKDOWN_LINK = re.compile(r"\]\(\s*<?([^)\s>]+\.md(?:#[^)\s>]*)?|#[^)\s>]+)>?\s*\)")
SITE_LINK = re.compile(r"https://boriken-dev\.github\.io/ai6/([A-Za-z0-9_./-]*)(#[A-Za-z0-9_-]+)?")
NAMED = re.compile(r"docs/([a-z0-9-]+\.md)`?,\s+(?:#\s+|//[/!]?\s+)?\"([^\"]+)\"")


class Page(html.parser.HTMLParser):
    """The anchors of a built page, and the text of its headings."""

    def __init__(self):
        super().__init__()
        self.ids, self.headings, self._open = set(), [], None

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if attrs.get("id"):
            self.ids.add(attrs["id"])
        if tag == "a" and attrs.get("name"):
            self.ids.add(attrs["name"])
        if re.fullmatch(r"h[1-6]", tag):
            self._open = ""
        elif tag == "a" and attrs.get("class") == "headerlink":
            self._close()

    def handle_endtag(self, tag):
        if re.fullmatch(r"h[1-6]", tag):
            self._close()

    def handle_data(self, data):
        if self._open is not None:
            self._open += data

    def _close(self):
        if self._open is not None:
            self.headings.append(" ".join(self._open.split()))
            self._open = None


def site(folder):
    """The built pages by their Markdown name (`index.md`, `agents.md`)."""
    pages = {}
    for file in pathlib.Path(folder).rglob("index.html"):
        parts = file.relative_to(folder).parts[:-1]
        if parts and parts[0] == "rust":
            continue
        page = Page()
        page.feed(file.read_text(encoding="utf-8"))
        pages["/".join(parts) + ".md" if parts else "index.md"] = page
    return pages


def links(name, text, pages):
    """(line, target page, anchor or heading, whether it is a heading) of each link in a file."""
    folder = posixpath.dirname(name)
    for number, line in enumerate(text.split("\n"), 1):
        if name.endswith(".md"):
            for match in MARKDOWN_LINK.finditer(line):
                address = match.group(1)
                if "://" in address:
                    continue
                path, _, anchor = address.partition("#")
                target = posixpath.normpath(posixpath.join(folder, path)) if path else name
                # CHANGELOG.md is also a page of the site, where its links start in docs/.
                if name == "CHANGELOG.md" and path and not target.startswith("docs/"):
                    target = posixpath.join("docs", target)
                if target.startswith("docs/"):
                    yield number, target[len("docs/") :], anchor, False
        for match in SITE_LINK.finditer(line):
            path = match.group(1).strip("/.")
            if path.startswith("rust") or "." in posixpath.basename(path):
                continue
            yield number, (path or "index") + ".md", (match.group(2) or "#")[1:], False
    # A pointer by heading name may break over two lines of a comment.
    for match in NAMED.finditer(text):
        number = text.count("\n", 0, match.start()) + 1
        words = re.sub(r"\s*\n\s*(?://[/!]?|#)?\s*", " ", match.group(2))
        yield number, match.group(1), words, True


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("site", help="folder `mkdocs build -d` wrote")
    parser.add_argument("--before", help="an older build, to find anchors that are gone")
    args = parser.parse_args()
    pages = site(args.site)
    if "index.md" not in pages:
        sys.exit(f"no built site in {args.site}")
    tracked = subprocess.run(
        ["git", "-C", str(ROOT), "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        capture_output=True,
        check=True,
    ).stdout.decode("utf-8")
    problems = []
    for name in sorted(set(filter(None, tracked.split("\0")))):
        file = ROOT / name
        if not name.endswith(TEXT) or not file.is_file():
            continue
        text = file.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n")
        for number, target, wanted, heading in links(name, text, pages):
            page = pages.get(target)
            if page is None:
                problems.append(f"{name}:{number}: no page {target}")
            elif heading:
                if wanted not in (h.strip() for h in page.headings):
                    problems.append(f'{name}:{number}: {target} has no heading "{wanted}"')
            elif wanted and wanted not in page.ids:
                problems.append(f"{name}:{number}: {target} has no anchor #{wanted}")
    if args.before:
        for target, old in sorted(site(args.before).items()):
            page = pages.get(target)
            if page is None:
                problems.append(f"{target}: the page is gone")
                continue
            # Anchors the theme makes for itself are all `__name`.
            gone = sorted(a for a in old.ids - page.ids if not a.startswith("__"))
            problems += [f"{target}: the anchor #{a} is gone" for a in gone]
    for problem in problems:
        print(problem)
    print(f"{len(problems)} broken", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
