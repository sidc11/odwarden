# Milestone 3: Invented-code detector

**Needs:** 2. **Result:** catches models, fields and XML ids that do not exist.
AI-written Odoo code often has these mistakes, and this check uses no tokens.

## Build
- Index of models, fields, methods, XML ids and module dependencies from
  `odoo_path` and `addons_paths`. Handle `_inherit`, `_inherits` and mixins.
  Save it and update only changed files.
- Checks:
  - Unknown model in `_inherit`, `comodel_name` or `env['...']`.
  - Unknown field in a view, `@api.depends` or a literal domain.
  - Unknown XML id in `ref`, `inherit_id`, `groups` or an action.
  - Code uses a module that is missing from `depends`.
  - New model without an access row (`ir.access` in Odoo 20).
  - New XML or CSV file missing from the manifest; Python file not imported.
  - Removed syntax: `attrs`, `states`, `<tree>`, `name_get`, and similar.
    Confirm each against the Odoo 20 source before adding it.
- Suggest the closest real name: "`partner_ids` not found, did you mean
  `partner_id`?"
- Certainty: report only when the whole dependency tree is indexed and the name
  is written directly in the code. If a module is missing (for example
  Enterprise) or a name is built at runtime, make it a hint for the AI and
  report nothing. `odwarden doctor` says which modules are missing.

## Done when
- [ ] Each check has positive and negative test samples.
- [ ] Official Odoo 20 modules give zero findings, or every finding is a
      proven real mistake.
- [ ] First index time and update time are measured and in PROGRESS.md.
- [ ] A missing Enterprise module gives hints only, nothing reported.
