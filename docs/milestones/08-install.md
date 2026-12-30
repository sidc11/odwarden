# Milestone 8: Easy installation

**Needs:** 7. **Result:** a new user is ready in
a few minutes.

## Build
- `odwarden init`: find the Odoo version and paths, create settings, install the
  Git hook and agent files. Show the changes and ask first.
- `odwarden doctor`: check Git, hook, Claude Code version and login, Odoo
  path and rule pack. Give the exact fix for each problem.
- `odwarden watch`: start the review after staging. Wait until changes stop,
  cancel outdated reviews, respect the token budget. Off by default.
- Release workflow for PyPI packages (Linux, macOS, Windows) and GitHub release
  files, started by hand only. Build and test the Linux package locally.
- `odwarden uninstall`: remove hooks and agent files, keep user changes.
- README with a short demo, privacy page, licence notices.

## Done when
- [ ] The locally built Linux package installs and works in a clean environment.
- [ ] `init` twice changes nothing the second time.
- [ ] With `watch`, a commit after a finished review takes under 1 second.

## Owner steps
- [ ] Decide to make the repository public (free macOS and Windows CI).
- [ ] Run the release workflow for macOS and Windows and check the results.
- [ ] Set up PyPI publishing and publish the first version.
