# Milestone 5: Confirmed findings only

**Needs:** 4. **Result:** only confirmed problems reach the user. This is the
most important milestone for trust in the product.

## Build
- Step 1, automatic validation. Delete an AI finding unless it names a real rule
  or a concrete failure, points to a changed line, and quotes code that exists.
- Step 2, AI verification. One separate call receives the remaining findings and
  the surrounding code. Its task is to **disprove** each one. Keep a finding only
  if it is confirmed with a concrete failure. No findings means no call.
- Unconfirmed findings are deleted, not turned into warnings. They do not appear
  in the terminal, report.md, JSON, dashboard or statistics.
- If verification cannot run, report only facts and mark the scan incomplete.
- `odwarden wrong <id>`: remove a false finding everywhere and do not report it
  again for the same code. Give it to the verifier as an example for that project.
- Merge duplicates. Cache by content, rules, model and prompt version.
- Evaluation set: about 30 changes, including correct code that looks suspicious
  (safe `sudo()`, parameterised SQL, a small bounded loop).
- `odwarden eval`: wrong findings, missed problems, tokens and time per model.
  Show the expected usage and ask before running. Compare at least two models.

## Targets (adjust after the first measurement, and record why)
- Wrong findings: under 5% of all reported findings.
- Serious planted problems caught: over 90%.
- Typical commit: under 30 seconds. Repeated scan: under 1 second.

Measured on 2026-12-31: all met with Sonnet, so they stay as they are. See `PROGRESS.md`.

## Done when
- [x] Results are in PROGRESS.md, including targets that were missed.
- [x] Results with and without step 2 are compared, to prove it is worth its tokens.
- [x] A test proves deleted findings appear in no output or issue table.
- [x] A finding marked wrong does not return in the next scan.
- [x] The same staged code gives the same answer twice, from cache.
