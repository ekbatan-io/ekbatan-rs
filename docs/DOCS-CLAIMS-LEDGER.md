# Docs claims ledger

Every checkable claim in `docs/learn/` and `docs/reference/` (and so in their website twins),
settled by a run on 2027-01-01: item 2 of the Rust-vs-Python audit, row D3 of
[AUDIT-ITEMS-LEDGER.md](AUDIT-ITEMS-LEDGER.md). A checkable claim is one a run can confirm or
refute: a default, a limit, an error or log text, a setting's name, what a call returns or writes,
what happens on a database, a measured number. Advice, design reasons and other software's
behaviour are left out, each ledger saying what it left out and why.

The pass ran in three parts, each with its own ledger, claim by claim:

| part | pages | claims | right | page fixed | code fixed | for the user |
| --- | --- | --- | --- | --- | --- | --- |
| [learn](DOCS-CLAIMS-LEDGER-learn.md) | 12 learn pages (not complete-project-setup, which `scripts/check-setup-guide.py` follows on the four databases) | 213 | 203 | 10 | 0 | 0 |
| [reference A](DOCS-CLAIMS-LEDGER-reference-a.md) | connecting, config files, migrations, schemagen, testing, transaction manager, multi-database, beside Java and Python, the four dialect pages, the tables pages | 1432 | 1368 | 63 | 1 | 0 |
| [reference B](DOCS-CLAIMS-LEDGER-reference-b.md) | sharding, repository, action, action plan, action executor, model, entity, model event, keyed locks, types across ports, local event handler, streaming, distributed jobs, observability, blocking and async | 551 | 521 | 30 | 0 | 1, decided |
| all | | 2196 | 2092 | 103 | 1 | 1, decided |

Reference A counts 95 of its right claims as settled by reading the code only, and 36 as about
Java, Python or Flyway, settled by their code or a recorded run; each is marked in its row.
Reference B's question (K47) is one of its 30 page fixes: the page gives both numbers.

- **The code fix** (`EKB-0363`): with `PGPASSFILE` set, `~/.pgpass` was also read when
  `PGPASSFILE`'s file had no line for the server; libpq reads one file, and so does Ekbatan now
  (`wallet-example/tests/pg_environment.rs`, step 6, failing before the fix).
- **The question** (reference B, K47): the Redis lock's 3 reconnection attempts, which its comment
  called Redisson's 3, where Redisson 4.8.0 sends a command up to 4 times. Decided in
  [DECISIONS-TO-REVIEW.md](DECISIONS-TO-REVIEW.md), "The docs claims pass": 3 kept, the comments
  corrected.
- **The tests the pass kept** are named in each ledger's rows, with the runs that settled them;
  every page fix is in the page and its website twin (`check-twins.py`).
