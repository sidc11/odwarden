<picture><source media="(prefers-color-scheme: dark)" srcset="assets/logo/odwarden-wordmark-dark.svg"><img src="assets/logo/odwarden-wordmark.svg" alt="OdWarden" width="320"></picture>

Checks Odoo code before it is committed, and reports only confirmed problems.

**Platform:** Linux only.

**Status:** in development. The commit guard works; the AI review and the
dashboard are not built yet.

## What works today

`git commit` is stopped when the changes contain:
- a secret with a known format, such as a private key or a GitHub token;
- Python or XML that cannot be parsed;
- an unresolved merge conflict;
- a forgotten debugger stop: `breakpoint()`, `pdb.set_trace()` or `debugger`;
- `t-raw` in a template, which no longer exists in Odoo 20;
- a model, field or XML id that does not exist, with the closest real name:
  "Field `partner_ids` on model `sale.order` does not exist. Did you mean `partner_id`?";
- a name from a module that is missing from `depends`;
- a new model that has an action but no access rights;
- a new XML, CSV or Python file that Odoo never loads;
- syntax that Odoo 20 removed, such as `attrs`, `<tree>`, `name_get` or `@api.multi`.

Names are only reported when the Odoo source and every module in `depends` can be
read. Otherwise OdWarden says which module is missing and reports none.

Only your own changes are reported, not problems that were already in the file.
Everything runs on your computer, without a network connection.

If a finding is correct but intended, such as a key made for a test, accept it
in a comment on the same line or the line above. The reason is required:

```python
# odwarden: ignore[security/exposed-secret] test key, not used anywhere
```

## Try it

Needs Git and [Rust](https://rustup.rs) 1.98 or newer.

```
cargo install --path .        # in this repository
cd /path/to/my-odoo-addons
odwarden hook install         # an existing pre-commit hook keeps running
```

| Command | Checks |
| --- | --- |
| `odwarden check` | What is staged |
| `odwarden check --working` | All changes since the last commit, and new files |
| `odwarden check --files <paths>` | Whole files or folders |
| `odwarden check --module <name>` | One whole module |
| `odwarden check --base <ref>` | The commits of this branch, for example `--base main` |

- `--format text`, `json` or `md` selects the output.
- Exit code 0 means passed, 1 blocked, 2 that OdWarden itself failed.
- `odwarden doctor` shows which modules are found and which are missing.
- `odwarden hook status` and `odwarden hook uninstall` do what they say.

Settings are optional, in `odwarden.toml` at the root of the repository:

```toml
addons_paths = ["."]          # folders that contain modules

[policy]
block_on = ["blocker"]
```

To check names, tell OdWarden where Odoo is. These paths differ per computer, so
put them in `~/.config/odwarden/odwarden.toml`. They are used in all repositories:

```toml
odoo_path = "~/odoo/20/odoo"               # the Odoo source code
addons_paths = ["~/odoo/20/enterprise"]    # other folders with modules
```

The first check reads all modules, which takes about a second. The result is
kept in `~/.cache/odwarden`, and later only changed files are read again.

## More

- [Plan](PLAN.md)
- [Progress](PROGRESS.md)
- [Design preview](design/preview.html) (download and open in a browser)

Released under the [Apache License 2.0](LICENSE). Developed by [Siddharth Chaudhari](https://github.com/sidc11). Not affiliated with Odoo S.A.
