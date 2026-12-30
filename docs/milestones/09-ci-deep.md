# Milestone 9: CI and deep checks

**Needs you first:** a test repository and an API key for CI.

**Needs:** 8. **Result:** rules cannot be skipped, and code can be tested in Odoo.

## Build
- `odwarden check --base <ref>` in CI, with GitHub and GitLab examples and
  findings shown on the changed lines.
- Claude API provider for CI, with a spending limit. Never expose the key to
  pull requests from forks.
- `odwarden check --deep`: AI may read and search the project, read-only.
- `odwarden try <module>`: install or update the module in a new temporary
  database, run its tests, report errors, then remove only that database.
  Never use an existing database.
- `commit-msg` hook for the `odoo-git` format, and a suggested message.
- Optional `odoo-stable-policy` checks.

## Done when
- [ ] A test pull request with a blocker cannot be merged.
- [ ] `--no-verify` locally is still caught in CI.
- [ ] `try` finds a broken view that text checks miss, and cleans up.

## Later
Odoo 19 rule pack, Codex provider, editor extension, team dashboard, licences.
