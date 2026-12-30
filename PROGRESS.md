# Progress

**Next: milestone 1**

| # | Milestone | Status |
| --- | --- | --- |
| 1 | [Commit guard](docs/milestones/01-commit-guard.md) | Not started |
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

## Open questions
- When to make the repository public.

## Measurements
- 2026-12-30: 6-line diff, Sonnet, no skill text: 5.5 s, 1,536 input and 547
  output tokens, $0.0116 at list price.

## Known problems
- None yet.

## Session notes
- No Rust code written yet. Git repository, logo and theme exist.
