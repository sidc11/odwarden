# Milestone 6: Manual and AI-agent workflow

**Needs:** 5. **Result:** easy to use by hand and with AI coding tools.

## Build
- `odwarden add <paths>`: check the files, then run `git add` only if they pass.
- `odwarden commit -m "..."`: check, show the summary, then run `git commit`.
  The hook reuses the result.
- `.odwarden/report.md`: confirmed problems only, as a fix list for an AI agent, ignored by Git.
- `odwarden fix`: save a restore point, then open Claude Code with the report.
  The user sees and approves the edits. Check again afterwards. Never commit.
- `odwarden undo`: go back to the restore point. Show what will change and ask.
- `odwarden explain <id>`: plain-language reason, what could go wrong, and a bad
  and good example. Use saved text first, so it normally needs no tokens.
- Commit summary: what changed in simple words, risky areas touched (access
  rights, `sudo`, data deletion), and a warning if the commit is very large.
- Agent guard: a Claude Code `PreToolUse` hook.
  - `git add`: run fact checks on those files and stop it if they fail.
  - `git commit`: allow it; the Git hook does the full review once.
  - `--no-verify` or changing `core.hooksPath`: stop it.
  - Check the current hooks documentation before building this.
- Project skill and `AGENTS.md` section: check, fix, check again, up to 3 times,
  then ask the user.

## Done when
- [ ] Claude Code runs `git add` on a bad file and is stopped with a clear reason.
- [ ] Blocked commit, fix, new check, commit works from start to end.
- [ ] `undo` restores staged, unstaged and new files exactly.
- [ ] The user's existing `.claude/settings.json` and `AGENTS.md` are kept.
