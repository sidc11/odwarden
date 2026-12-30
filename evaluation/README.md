# Evaluation set

Small changes to one Odoo 20 module, for `odwarden eval`. Most have a planted
problem. Those that start with `ok_` are correct and only look suspicious, so
every finding in them is wrong.

- `_base/`: the module before the change, for all cases.
- `<case>/before/`: files that are different before the change. Optional.
- `<case>/after/`: the new and changed files.
- `<case>/case.toml`: why the change is a problem or not, and where.

In `case.toml`, every `[[problem]]` has the file, a part of the line, words of which a
finding must contain one, and `serious = true` for a security hole, a crash, wrong
data or an unlimited query in a loop. `[[also_true]]` is a real problem that was not
planted: reporting it is not wrong, and missing it does not count.

The code must not say what is wrong with it. The files are only samples: do not use
them in a real project.
