# Milestone 9: CI and deep checks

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
- [x] `check --base` fails for a branch with a blocker, including a commit made
      with `--no-verify`, using the same commands as the CI example.
- [x] The Claude API provider passes its tests against a fake server.
- [x] `try` finds a broken view that text checks miss, and cleans up.

## Owner steps
- [ ] Add an API key as a CI secret and try the provider with real calls.
- [ ] Make the check required on GitHub and confirm that a pull request with a
      blocker cannot be merged.

## Later
Odoo 19 rule pack, Codex provider, editor extension, team dashboard, licences.
