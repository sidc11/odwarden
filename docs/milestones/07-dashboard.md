# Milestone 7: Dashboard

**Needs:** 6. **Result:** `odwarden dashboard` shows every scan in the browser.

## Build
- axum, askama, htmx, plain CSS, uPlot, syntect. All files inside the program;
  no internet or Node.js.
- Follow `design/preview.html`. Take every colour from `design/theme.css`; embed
  that file, do not copy its values. Logos are in `assets/logo/`.
- Pages: Overview, Scans, Scan details, AI calls, Exceptions, Settings (view),
  Help, About.
- Help, available offline: getting started, commands, what each result means,
  fixing a blocked commit, wrong findings, exceptions, tokens and cost, privacy,
  troubleshooting. Searchable. Findings link to the matching help section.
- About: developer (Siddharth Chaudhari, github.com/sidc11), report-a-bug link,
  program and rule pack versions, database location, licences, a "copy
  diagnostics" button that never includes source code or secrets, and a note
  that the project is not affiliated with Odoo S.A.
- Theme choice: System, Light, Dark. Remember it and apply it before the page is
  drawn, so there is no flash.
- Show confirmed problems only. No "dismissed" or "suspicious" list or count.
- "Not a problem" button on a finding: same as `odwarden wrong`.
- Scan details: coloured diff, findings on their lines, "copy fix prompt".
- AI calls: check type (including verification), full prompt and response, input/output/cache tokens,
  cost labelled "list-price estimate", time.
- "Run scan" button for a known project, with live progress.
- Filters by project, branch, date and result.
- Delete old prompts after 90 days by default; export a scan as Markdown.
- Security: listen on 127.0.0.1 only, session token, check Host and Origin,
  escape all code, prompts and responses.

## Done when
- [ ] Text contrast is at least 4.5:1 in both themes; keyboard use works.
- [ ] Every command in Help exists in `odwarden --help` (automatic test).
- [ ] A deleted finding appears on no page except inside the raw AI response.
- [ ] Token totals match the saved records and `odwarden stats`.
- [ ] Code containing `<script>` is displayed as text.
- [ ] Requests with a wrong Host, Origin or token are refused.
- [ ] Pages stay fast with 5,000 scans.
- [ ] Checked in a real browser in both modes, narrow and wide.
