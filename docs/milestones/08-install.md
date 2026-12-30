# Milestone 8: Easy installation

**Needs you first:** choose the licence and approve any publishing.

**Needs:** 7, and the licence decision. **Result:** a new user is ready in
a few minutes.

## Build
- `odwarden init`: find the Odoo version and paths, create settings, install the
  Git hook and agent files. Show the changes and ask first.
- `odwarden doctor`: check Git, hook, Claude Code version and login, Odoo
  path and rule pack. Give the exact fix for each problem.
- `odwarden watch`: start the review after staging. Wait until changes stop,
  cancel outdated reviews, respect the token budget. Off by default.
- PyPI packages for Linux, macOS and Windows; GitHub release files.
- `odwarden uninstall`: remove hooks and agent files, keep user changes.
- README with a short demo, privacy page, licence notices.

## Done when
- [ ] Clean install works on Linux, and on macOS and Windows through CI.
- [ ] `init` twice changes nothing the second time.
- [ ] With `watch`, a commit after a finished review takes under 1 second.
- [ ] Publishing happens only after the user approves it.
