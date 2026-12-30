# Milestone 1: Commit guard

**Result:** `git commit` is blocked when staged files contain a secret, a syntax
error or merge markers. Usable from day one, no AI.

## Build
- Cargo project (the Git repository exists), module layout from PLAN.md section 10.
- `odwarden check` with a scope: `--staged` (default), `--working`,
  `--files <paths>`, `--module <name>`, `--base <ref>`.
- One "snapshot" type that gives file content and changed lines for each scope.
  Read staged content from the index and respect `GIT_INDEX_FILE`.
- Checks: known secret formats, Python and XML syntax, merge markers. Report
  only what is certain; no "looks like a password" guesses.
- Finding type: rule id, severity, file, line, message, fix, source.
- Output: `--format text|json|md`. Exit 0 = pass, 1 = blocked, 2 = tool error.
- `odwarden hook install|uninstall|status`. Keep existing hooks and support
  `core.hooksPath`.
- `odwarden.toml` loading with defaults.
- GitHub Actions: fmt, clippy and tests on Linux only, for pull requests and
  main. Cancel outdated runs. (Private repositories have limited free minutes.)

## Test
Partly staged file, new/renamed/deleted/binary file, first commit in an empty
repository, file name with spaces, `git commit -a`, Git worktree, existing hook.

## Done when
- [x] A staged syntax error blocks a real `git commit`; fixing it allows it.
- [x] A bad line that is in the working tree but not staged does not block.
- [x] Secrets are masked in all output.
- [x] An existing hook still runs after install, and uninstall restores it.
- [x] A 20-file commit is checked in under 1 second.
