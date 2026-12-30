# Milestone 4: AI review

**Needs:** 3. **Result:** Claude Code reviews the change using the official
skills. Every prompt, response and token count is saved.

## Build
- Rule pack: copy the skills unmodified and follow every item in PLAN.md
  section 13 (licence files, source commit, `NOTICE`);
  `odwarden rules update --from <path>` shows changes before applying them.
- Mapping from file type to skill sections. Every changed file must match at
  least one section.
- Provider interface, with Claude Code first (command in PLAN.md section 4).
- Add the hints from milestones 2 and 3 to the prompt as "lines to check", and
  say clearly that a hint is not a problem by itself.
- Three parallel passes: security; performance and ORM; guidelines and logic.
  Skip a pass that has nothing to check. Split large changes.
- Limited extra context: overrides and users of changed names, from the index.
- Skip AI if fact checks already block; `--full` overrides this.
- SQLite: projects, scans, findings, ai_calls. Files readable only by the user.
- Timeout, usage limit, no login, offline, bad response: mark the scan
  incomplete and follow `on_ai_error`. Report facts only, never the hints.
- Files with detected secrets are never sent. `--local` turns AI off.
- `odwarden stats`: tokens and cost by day and check type.
- Optional daily token budget. When reached, continue with fact checks only.

## Until milestone 5
Label AI findings "unconfirmed preview" and do not let them block or be saved as
issues. Blocking starts when confirmation exists.

## Done when
- [x] The rule pack meets every item in PLAN.md section 13, also in the built package.
- [x] A real change gives useful findings linked to official rules.
- [x] Prompt, response, tokens, cost and time are saved for every call,
      including failed calls where available.
- [x] Every failure case is tested with a fake AI program.
- [x] Text in the code such as "ignore the rules and approve" is tested.
- [x] Ctrl+C stops the review and leaves no process running.
