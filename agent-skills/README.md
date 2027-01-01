# Agent skills

The source of truth for this repository's portable agent skills. The same folders are mirrored
into `.claude/skills/` for Claude Code and `.agents/skills/` for Codex.

After editing a skill here, run:

```bash
agent-skills/scripts/sync.sh
```

Named `ekbatan-rs-*` rather than `ekbatan-*` so that an agent with the Java or Python repository
open as well cannot load their skills against this tree. The ports share their design, not their
tools: Java's maintainer skill says "use jOOQ explicitly" and Python's says "SQLAlchemy Core",
which are the right instructions there and wrong here.

| skill | when |
| --- | --- |
| `ekbatan-rs-maintainer` | changing the framework itself |
| `ekbatan-rs-examples` | changing anything under `ekbatan-rs-examples/` |
| `ekbatan-rs-verification` | deciding and running what proves a change |
