# Progress

**Next: milestone 2**

| # | Milestone | Status |
| --- | --- | --- |
| 1 | [Commit guard](docs/milestones/01-commit-guard.md) | Done |
| 2 | [Fact checks and hints](docs/milestones/02-facts-and-hints.md) | Not started |
| 3 | [Invented-code detector](docs/milestones/03-invented-code.md) | Not started |
| 4 | [AI review](docs/milestones/04-ai-review.md) | Not started |
| 5 | [Confirmed findings only](docs/milestones/05-accuracy.md) | Not started |
| 6 | [Manual and AI-agent workflow](docs/milestones/06-workflow.md) | Not started |
| 7 | [Dashboard](docs/milestones/07-dashboard.md) | Not started |
| 8 | [Easy installation](docs/milestones/08-install.md) | Not started |
| 9 | [CI and deep checks](docs/milestones/09-ci-deep.md) | Not started |

## Decisions
- 2026-12-31: Rust; axum, askama, htmx, plain CSS, uPlot, syntect; SQLite.
- 2026-12-31: AI unavailable means allow the commit with a notice. Facts
  still block.
- 2026-12-31: Odoo 20 only for the first version.

- 2026-12-31: Only confirmed problems are reported, in any output. Local pattern
  matches are private hints for the AI. No lint or style checks, no Ruff, no
  baseline.

- 2026-12-31: Logo follows OdHive and OdPulse: hexagon "O" with a violet shield.
  Colours only in `design/theme.css`; design reference in `design/preview.html`.
- 2026-12-31: Apache 2.0 licence, with `NOTICE`. The official Odoo skills keep their own licence
  (LGPLv3) in `rulepacks/`, with notices.
- 2026-12-31: GitHub repository `sidc11/odwarden`, private until the owner
  decides to make it public.

- 2026-12-31: Linux only. No macOS or Windows support.

- Milestone 1: syntax is checked with `ruff_python_parser` (pinned, only the parser, not
  the linter) and `roxmltree`, because tree-sitter accepts broken code. tree-sitter
  stays the plan for hints in milestone 2.
- Milestone 1: only changed lines are reported for `--staged`, `--working` and `--base`.
  A syntax error is skipped when the file was already broken and the error is on
  an unchanged line. `--files` and `--module` report whole files.
- Milestone 1: no finding for password-protected private keys, Google `AIza` keys (public by
  design), test keys, or an AWS key id without its secret nearby.
- Milestone 1: `odwarden.toml` is read from disk, not from the index: it is a setting,
  not reviewed code.
- Milestone 1: the hook runs the existing hook first, then the check. If the
  program is missing or fails, the commit is blocked with an explanation.
- Milestone 1: a `core.hooksPath` outside the repository needs `hook install --shared`,
  because it affects other repositories.

## Open questions
- When to make the repository public.

## Measurements
- 2026-12-30: 6-line diff, Sonnet, no skill text: 5.5 s, 1,536 input and 547
  output tokens, $0.0116 at list price.
- 2026-12-31: 20 changed Odoo files, index of 52,517 files, release build: 22 ms
  for the check, 0.3 s for the whole `git commit`.
- 2026-12-31: whole Odoo 20 Community and Enterprise source, 101,503 text files:
  25 findings, all real private keys or invalid XML. Six were blank XML files
  used as placeholders; those are now accepted.
- 2026-12-31: 3,000 randomly damaged Odoo files compared with CPython 3.12 and lxml:
  no false positives; missed 1 of 729 invalid Python and 7 of 908 invalid XML files.

## Known problems
- Only what the parser rejects is found: errors that Python raises later, such as
  `return` outside a function, may be missed.
- Files over 10 MB and files not in UTF-8 are only mentioned, not (fully) checked.
- A real private key made for tests is reported too. Exceptions come in milestone 2.
- Extreme nesting (about 300,000 brackets) crashes the parser; the commit is then
  blocked.
- If the pre-commit framework is installed again, it replaces our block. Run
  `odwarden hook install` again.

## Session notes
- Checks see only `Snapshot` (`src/git/snapshot.rs`); add new facts in `src/checks/`.
- All output goes through `Report::render`, which masks secrets.
- Tests build fake secrets from parts, so that no file contains one.
