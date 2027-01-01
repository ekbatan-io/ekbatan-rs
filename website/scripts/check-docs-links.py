#!/usr/bin/env python3
"""Every link in docs/ leads somewhere.

    python3 website/scripts/check-docs-links.py

In each docs/**/*.md, outside code:

- `/learn/<slug>/` and `/reference/<path>/`, the website's addresses, must name a docs page:
  docs/learn/<slug>.md, docs/reference/<path>.md (`/learn/` and `/reference/` are the sections'
  own pages);
- a relative link (`LEDGER.md`, `../ekbatan/src/lib.rs`) must name a file or folder of the
  repository, from the page's own folder, as GitHub reads it;
- a `#part` must be one of the target page's headings, as GitHub and the website make their ids
  (`## Driver settings` is `#driver-settings`; a second `## Example` is `#example-1`).

Links to other sites are not followed. `npm run check` checks the built website's links.
"""

import os
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
DOCS = ROOT / "docs"

# A link's text may go on over the next lines of its paragraph.
LINK = re.compile(r"!?\[(?:[^\]\n]|\n(?!\n))*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
CODE_SPAN = re.compile(r"``.+?``|`[^`]*`")


def outside_code(text: str):
    """Each line outside fenced code, with its number."""
    fence = 0
    for number, line in enumerate(text.splitlines(), 1):
        stripped = line.strip()
        ticks = len(stripped) - len(stripped.lstrip("`"))
        if fence:
            if ticks >= fence and stripped == "`" * ticks:
                fence = 0
            continue
        if ticks >= 3:
            fence = ticks
            continue
        yield number, line


def slug(heading: str) -> str:
    """The id GitHub and the website give a heading (github-slugger): its text, lower case, with
    no punctuation but `-` and `_`, a space made `-`. A link counts as its text; an HTML tag,
    outside code, as nothing."""
    text = ""
    for part in re.split(r"(`+[^`]*`+)", heading):
        if not part.startswith("`"):
            part = re.sub(r"<[^>]+>", "", re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", part))
        text += part
    return re.sub(r"[^\w\- ]", "", text.lower()).replace(" ", "-")


ANCHORS: dict[pathlib.Path, set[str]] = {}


def anchors(page: pathlib.Path) -> set[str]:
    if page not in ANCHORS:
        found, seen = set(), {}
        for _, line in outside_code(page.read_text()):
            heading = re.match(r"#{1,6}\s+(.*?)\s*#*\s*$", line)
            if heading:
                base = slug(heading.group(1))
                count = seen.get(base, 0)
                seen[base] = count + 1
                found.add(base if count == 0 else f"{base}-{count}")
        found.update(re.findall(r'<a\s+(?:id|name)="([^"]+)"', page.read_text()))
        ANCHORS[page] = found
    return ANCHORS[page]


DOC_PAGES = {p.relative_to(DOCS).with_suffix("").as_posix() for p in DOCS.rglob("*.md")}


def problem(page: pathlib.Path, target: str) -> str | None:
    """Why `target`, a link on `page`, leads nowhere; None when it leads somewhere."""
    if re.match(r"[a-zA-Z][a-zA-Z0-9+.-]*:", target):
        return None  # another site, or mailto:
    path, _, anchor = target.partition("#")
    if not path:
        target_page = page
    elif path.startswith("/"):
        site = re.fullmatch(r"/(learn|reference)/(.*?)/?", path)
        if not site:
            return "is not a docs page's address (/learn/<page>/ or /reference/<page>/)"
        if not site.group(2):
            return None  # the section's own page
        name = f"{site.group(1)}/{site.group(2)}"
        if name not in DOC_PAGES:
            return f"names no docs page: docs/{name}.md doesn't exist"
        target_page = DOCS / f"{name}.md"
    else:
        target_page = (page.parent / path).resolve()
        if not target_page.exists():
            return f"names no file: {os.path.relpath(target_page, ROOT)} doesn't exist"
    if anchor and target_page.suffix == ".md" and anchor not in anchors(target_page):
        return f"names no heading of {os.path.relpath(target_page, ROOT)}: #{anchor}"
    return None


def main() -> int:
    problems, links = [], 0
    for page in sorted(DOCS.rglob("*.md")):
        text = page.read_text()
        kept = [""] * len(text.splitlines())
        for number, line in outside_code(text):
            kept[number - 1] = CODE_SPAN.sub("", line)
        prose = "\n".join(kept)
        for link in LINK.finditer(prose):
            links += 1
            why = problem(page, link.group(1))
            if why:
                number = prose.count("\n", 0, link.start(1)) + 1
                problems.append(f"{page.relative_to(ROOT)}:{number}: ({link.group(1)}) {why}")
    for line in problems:
        print(line)
    pages = len(list(DOCS.rglob("*.md")))
    print(f"{links} link(s) in {pages} docs page(s)" + (f", {len(problems)} lead nowhere" if problems else ", each leads somewhere"))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
