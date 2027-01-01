#!/usr/bin/env python3
"""Every Learn and Reference page has a docs/ twin at the same path, and the other way round, and
the two say the same.

    python3 website/scripts/check-twins.py

website/src/pages/learn/<slug>.mdx       <->  docs/learn/<slug>.md
website/src/pages/reference/<path>.mdx   <->  docs/reference/<path>.md
(an index.mdx is <dir>.md's twin: reference/tables/index.mdx <-> docs/reference/tables.md)

Each .mdx is turned into the .md it stands for, which must be the docs/ page line for line. What
the website writes its own way, and the .md form of each:

- the frontmatter: its title is the `# Title` line and its lead the paragraph under it (a
  `<code>` in the lead is a code span); the other keys and the imports have no .md form;
- <ModeTabs>: its <div slot="sync"> and <div slot="async"> samples are written one after the
  other, under **Blocking** and **Async** labels;
- <LearnPager ... />: nothing. Every Learn page has one, naming the page itself, with its import,
  and is listed in website/src/lib/learn.ts, whose order the pager follows;
- <CodeBlock filename="src/x.rs" language="rust" code={`...`} />: a ```rust block whose first
  line is `// src/x.rs`;
- <GuidedFlow variant="..." />: the text picture in GUIDED_FLOW;
- <AliasRenameFlow oldName="..." newName="..." handlerClass="..." />: the numbered list in
  ALIAS_RENAME_FLOW;
- MEDIUM: the few sentences about how the page itself shows the two modes (a switch on the
  website, two samples in docs/).

Anything else that differs is printed as a diff, and the check fails.
"""

import difflib
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
PAGES = ROOT / "website" / "src" / "pages"
DOCS = ROOT / "docs"

GUIDED_FLOW = {
    "broken": """```text
two writes, two systems

  app --> database   (state saved)
  app --> broker     (publish failed)
              |
          consumer   (no events)

a crash between the writes: the database and the broker disagree
```""",
    "outbox": """```text
one write, plus the outbox

  app
   |
  database, one transaction:  [ state ] [ events ]
   |
  broker   (later, by reading the events table)
   |
  consumer
```""",
}

ALIAS_RENAME_FLOW = """1. Before the deploy, delivery rows are queued under the old name, `{oldName}`.
2. After the deploy, the handler's `name()` is `{newName}` and its `aliases()`
   keep `{oldName}`. The fan-out job writes new rows under the new name.
3. The handling job finds the handler for the old rows through the alias, and for the new rows
   through the name: both reach `{handlerClass}`.
4. Once no row under the old name is waiting, the alias can go."""

# page: [(the website's text, the docs/ text)]
MEDIUM = {
    "learn/getting-started": [
        (
            "Samples that differ come twice. The **Blocking** tab is `ekbatan::blocking`: plain"
            " functions. The **Async** tab is `ekbatan::aio`, where database calls are awaited."
            " Both run the\n",
            "Samples that differ come twice. **Blocking** is the blocking API, `ekbatan::blocking`:"
            " plain\nfunctions. **Async** is `ekbatan::aio`, where database calls are awaited."
            " Both run the\n",
        )
    ],
    "reference/runtime/blocking-and-async": [
        (
            "On this site, code that differs between the two is shown with a **Blocking | Async**"
            " switch.\nPicking one flips every switch on every page.\n",
            "In these pages, code that differs between the two is shown twice: under **Blocking**"
            " and under\n**Async**.\n",
        )
    ],
}


def site_pages() -> dict[str, pathlib.Path]:
    out = {}
    for section in ("learn", "reference"):
        for page in (PAGES / section).rglob("*.mdx"):
            rel = page.relative_to(PAGES).with_suffix("")
            if rel.name == "index":
                rel = rel.parent
            out[rel.as_posix()] = page
    return out


def doc_pages() -> dict[str, pathlib.Path]:
    out = {}
    for section in ("learn", "reference"):
        for page in (DOCS / section).rglob("*.md"):
            out[page.relative_to(DOCS).with_suffix("").as_posix()] = page
    return out


def yaml_string(value: str) -> str:
    """A one-line YAML scalar: double-quoted, single-quoted or plain."""
    if value.startswith('"'):
        return json.loads(value)
    if value.startswith("'"):
        return value[1:-1].replace("''", "'")
    return value


def code_block(match: re.Match) -> str:
    attrs = dict(re.findall(r'(\w+)="([^"]*)"', match.group(1)))
    if attrs.get("language") != "rust":
        return match.group(0)  # no rule for it: shows in the diff
    code = re.sub(r"\\([`$\\])", r"\1", match.group(2))
    return f"```rust\n// {attrs['filename']}\n{code}\n```"


def as_markdown(mdx: str) -> str:
    """The .md that an .mdx page stands for."""
    front = re.match(r"---\n(.*?)\n---\n", mdx, re.S)
    keys = {}
    for line in front.group(1).splitlines():
        key, _, value = line.partition(":")
        keys[key.strip()] = yaml_string(value.strip())
    body = mdx[front.end() :].lstrip("\n")
    while body.startswith("import "):
        body = body.split("\n", 1)[1].lstrip("\n")
    head = f"# {keys['title']}\n\n"
    if keys.get("lead"):
        head += re.sub(r"<code>(.*?)</code>", r"`\1`", keys["lead"]) + "\n\n"
    text = head + body

    text = text.replace('<ModeTabs>\n<div slot="sync">\n', "**Blocking**\n")
    text = text.replace('</div>\n<div slot="async">\n', "**Async**\n")
    text = re.sub(r"</div>\n</ModeTabs>\n\n?", "", text)
    text = re.sub(r"\n*<LearnPager [^\n]*/>\n*", "\n\n", text)
    text = re.sub(r"<CodeBlock((?:\s+\w+=\"[^\"]*\")*)\s+code=\{`((?:[^`\\]|\\.)*)`\}\s*/>", code_block, text)
    text = re.sub(r'<GuidedFlow variant="(\w+)" />', lambda m: GUIDED_FLOW.get(m.group(1), m.group(0)), text)
    text = re.sub(
        r"<AliasRenameFlow((?:\s+\w+=\"[^\"]*\")*)\s*/>",
        lambda m: ALIAS_RENAME_FLOW.format(**dict(re.findall(r'(\w+)="([^"]*)"', m.group(1)))),
        text,
    )
    return text.rstrip("\n") + "\n"


def content_problems(name: str, site: pathlib.Path, doc: pathlib.Path) -> list[str]:
    expected = as_markdown(site.read_text())
    problems = []
    for website_text, docs_text in MEDIUM.get(name, []):
        if expected.count(website_text) != 1:
            problems.append(
                f"{site.relative_to(ROOT)}: MEDIUM's text for this page is not on it once;"
                f" update MEDIUM in {pathlib.Path(__file__).relative_to(ROOT)}:\n  {website_text!r}"
            )
        expected = expected.replace(website_text, docs_text)
    actual = doc.read_text().rstrip("\n") + "\n"
    if actual != expected:
        diff = difflib.unified_diff(
            actual.splitlines(),
            expected.splitlines(),
            f"{doc.relative_to(ROOT)}",
            f"{site.relative_to(ROOT)} (as .md)",
            lineterm="",
            n=1,
        )
        problems.append(f"{doc.relative_to(ROOT)} says something else than its website twin:\n" + "\n".join(diff))
    return problems


LEARN_PAGER_IMPORT = 'import LearnPager from "../../components/LearnPager.astro";'


def pager_problems(site: dict[str, pathlib.Path]) -> list[str]:
    """Each Learn page's pager: one <LearnPager current="<its slug>" />, imported, and the slug in
    learn.ts's list, which gives the pager its previous and next pages."""
    listed = set(re.findall(r'slug: "([^"]+)"', (ROOT / "website/src/lib/learn.ts").read_text()))
    problems = []
    for name, page in sorted(site.items()):
        if not name.startswith("learn/"):
            continue
        slug = name.removeprefix("learn/")
        text = page.read_text()
        where = page.relative_to(ROOT)
        pagers = re.findall(r"<LearnPager [^\n]*/>", text)
        if pagers != [f'<LearnPager current="{slug}" />']:
            problems.append(f'{where}: needs one <LearnPager current="{slug}" />; has {pagers or "none"}')
        if LEARN_PAGER_IMPORT not in text.splitlines():
            problems.append(f"{where}: LearnPager is not imported ({LEARN_PAGER_IMPORT})")
        if slug not in listed:
            problems.append(f"{where}: {slug} is not in website/src/lib/learn.ts, so no pager leads to it")
    return problems


def main() -> int:
    site, docs = site_pages(), doc_pages()
    problems = [f"website only (no docs/{p}.md): {p}" for p in sorted(site.keys() - docs.keys())]
    problems += [f"docs only (no website page): docs/{p}.md" for p in sorted(docs.keys() - site.keys())]
    both = sorted(site.keys() & docs.keys())
    for name in both:
        problems += content_problems(name, site[name], docs[name])
    problems += pager_problems(site)
    for line in problems:
        print(line)
    print(f"{len(both)} page(s) in both" + (f", {len(problems)} problem(s)" if problems else ", each the same as its twin"))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
