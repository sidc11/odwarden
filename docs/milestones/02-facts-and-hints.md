# Milestone 2: Fact checks and hints

**Needs:** 1. **Result:** problems that are certain are blocked instantly.
Suspicious code is only noted privately, for the AI to judge in milestone 4.

## Two separate types in the code
- **Fact:** can be proven without judgement. It becomes a finding.
- **Hint:** a line worth a closer look. It is not a finding. It is never shown,
  counted, saved as an issue or used to block.

Use different Rust types, so a hint cannot be reported by accident.

## Build
- Facts: syntax errors, merge markers, invalid XML, `breakpoint()`/`pdb` and
  `debugger` left in changed code, `t-raw` in Odoo 20 templates.
- Hints, using tree-sitter and the "sweep for" table in `odoo-security`:
  - Security: SQL built from strings, `sudo`, `eval`, `pickle`, `csrf=False`,
    `Markup`, `open`, public methods, token compared with `==`.
  - Performance: `search`, `search_count`, `_read_group`, `create`, `write` in
    a loop; large x2many reads.
  - Correctness: `cr.commit()`, mutable defaults, broad `except`.
- Secrets: a private key or a known key format is a fact. A general
  "looks like a password" match is a hint, and its value is masked.
- Exceptions: `odwarden: ignore[rule-id] reason`; the reason is required.
- `odwarden debug hints`: developer-only command for testing the hints.

No style or lint checks. Ruff is not used.

## Done when
- [ ] Every fact and hint has one matching and one non-matching test sample.
- [ ] Facts give **zero** wrong findings on the official Odoo 20 addons. A fact
      that is ever wrong becomes a hint.
- [ ] Hints do not appear in text, Markdown or JSON output.
- [ ] A normal commit is checked in under 1 second.
