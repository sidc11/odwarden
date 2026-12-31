# Privacy

OdWarden has no server, no account and no telemetry. It never contacts its developer.

## What leaves your computer

Only the AI review sends something: through Claude Code with your own account, or, only when you choose
`claude-api` in your own settings, to the Claude API with your key:

- the changed lines, and code around them from the same files: 12 lines for the first
  question and 150 for the second one;
- a few pieces of other files that the change touches: at most 6 other definitions of a changed
  method, and 20 lines that use a changed name. They can come from your other modules, Odoo or
  Odoo Enterprise;
- short facts about the change, such as the names of files and models;
- the official Odoo rules;
- code of findings that you marked as wrong in this project, with your reason, as an example.

What the provider does with it depends on your contract with them. See the
[data usage page of Claude Code](https://code.claude.com/docs/en/data-usage).

Before anything is sent:
- a file with a known secret, in its old or new version, is left out completely;
- values that look like a password are replaced by a mask. This can miss a secret with an
  unusual form, so never put real passwords in code.

The AI gets no tools: it cannot read other files, run commands or change anything.

`odwarden check --deep` is the exception, and only runs when you type it. The AI can then read and search a
temporary copy of the project, and what it reads is sent to the provider. The copy has only files with
code that Git knows, without files with a known secret, and with the same masks. It cannot
read anything else on your computer, run commands or change anything.

The key for the API is only read from `ANTHROPIC_API_KEY`. It is not saved, shown or used for forks.

These never use the network: the local checks, the dashboard, `init`, `watch` itself, `explain`,
`undo`, `message` and `uninstall`. `try` talks to your PostgreSQL server, and runs the code of your module. `odwarden doctor` starts Claude Code to ask for its version and login; it
sends no code. `odwarden fix` opens a normal session of Claude Code, which can read your project.

## Switch the AI off

- For one check: `odwarden check --local`.
- For a repository, in `odwarden.toml`, or for all, in `~/.config/odwarden/odwarden.toml`:

  ```toml
  [ai]
  provider = "none"
  ```

  "Off" always wins: a repository cannot switch the AI on when you switched it off.

## What is saved, and where

| Place | Content |
| --- | --- |
| `~/.local/share/odwarden/` | Scans with their code, findings, prompts, answers, token counts. Only you can read it |
| `~/.cache/odwarden/` | Names of models, fields and XML ids. Only you can read it |
| `~/.config/odwarden/odwarden.toml` | Your settings |
| `.odwarden/report.md` in a repository | The problems of the last check. Git ignores it |
| `.odwarden/try.log` in a repository | The log of Odoo from the last `odwarden try` |
| `.git/odwarden/` in a repository | Restore points of `odwarden fix`, with your code |

Prompts, answers and the code of scans are deleted after 90 days (`keep_prompts_days`).
Findings and token counts stay.

## Delete everything

`odwarden uninstall` removes the hook and the files for AI agents from a repository, and lists
the folders above that still exist. Delete these yourself when you do not need them any more.
