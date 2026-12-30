//! Code for older versions that no longer works in Odoo 20. Every entry was
//! checked against the Odoo 20 source: nothing there defines or calls it.

use crate::index::registry::Lookup;

use super::Checker;

const RULE: &str = "odoo/removed";

/// Methods that Odoo called or offered on every model.
const METHODS: [(&str, &str); 12] = [
    (
        "name_get",
        "Compute `display_name` in `_compute_display_name`.",
    ),
    ("check_access_rights", "Use `check_access` or `has_access`."),
    ("check_access_rule", "Use `check_access` or `has_access`."),
    ("user_has_groups", "Use `self.env.user.has_group`."),
    (
        "toggle_active",
        "Use `action_archive` or `action_unarchive`.",
    ),
    ("_check_recursion", "Use `_has_cycle`."),
    ("fields_view_get", "Use `get_view`."),
    (
        "invalidate_cache",
        "Use `invalidate_model` or `invalidate_recordset`.",
    ),
    ("get_xml_id", "Use `get_external_id`."),
    ("message_post_with_view", "Use `message_post_with_source`."),
    (
        "message_post_with_template",
        "Use `message_post_with_source`.",
    ),
    ("_company_default_get", "Use `self.env.company`."),
];

const DECORATORS: [&str; 9] = [
    "one",
    "multi",
    "returns",
    "cr",
    "cr_uid",
    "cr_uid_ids",
    "model_cr",
    "model_cr_context",
    "noguess",
];

pub fn method(checker: &mut Checker, name: &str, model: &str, line: u32) {
    // Only an override is useless. A model may have its own method with a call.
    if matches!(name, "name_get" | "fields_view_get")
        && checker.registry.is_complete()
        && checker.registry.model(model) == Lookup::Found
        && !is_called(checker, name)
    {
        let fix = METHODS.iter().find(|(old, _)| *old == name);
        checker.fact(
            RULE,
            line,
            format!("Odoo 20 no longer calls `{name}`, so this method has no effect."),
            fix.map_or("", |(_, fix)| fix),
        );
    }
}

fn is_called(checker: &Checker, name: &str) -> bool {
    let source = String::from_utf8_lossy(&checker.file.content);
    let call = format!(".{name}(");
    source
        .match_indices(&call)
        .any(|(at, _)| !source[..at].ends_with("super()"))
}

/// A call on records whose model is known.
pub fn call(checker: &mut Checker, name: &str, model: &str, line: u32) {
    let fix = match name {
        "get_param" | "set_param" if model == "ir.config_parameter" => {
            "Use the method for the type, such as `get_str`, `get_bool`, `set_str` or `set_int`."
        }
        _ => match METHODS.iter().find(|(old, _)| *old == name) {
            Some((_, fix)) => fix,
            None => return,
        },
    };
    if checker.registry.is_complete()
        && checker.registry.model(model) == Lookup::Found
        && !checker.registry.may_have_method(model, name)
    {
        checker.fact(
            RULE,
            line,
            format!("Method `{name}` does not exist in Odoo 20."),
            fix,
        );
    }
}

pub fn decorator(checker: &mut Checker, name: &str, line: u32) {
    if DECORATORS.contains(&name) {
        checker.fact(
            RULE,
            line,
            format!("`@api.{name}` does not exist in Odoo 20, so the file cannot be loaded."),
            "Delete the decorator. Methods work on a set of records by default.",
        );
    }
}

pub fn class_attribute(checker: &mut Checker, name: &str, line: u32) {
    let fix = match name {
        "_sql_constraints" => "Define a `models.Constraint` on the model for each entry.",
        "_constraints" => "Use a method with `@api.constrains`.",
        _ => return,
    };
    checker.fact(
        RULE,
        line,
        format!("Odoo 20 ignores `{name}`, so these rules are not enforced."),
        fix,
    );
}

pub fn python_import(checker: &mut Checker, name: &str, line: u32) {
    if name == "odoo.osv" || name.starts_with("odoo.osv.") || name == "openerp" {
        checker.fact(
            RULE,
            line,
            format!("`{name}` does not exist in Odoo 20, so the file cannot be loaded."),
            "Use `from odoo.fields import Domain` to combine domains, or `odoo.models`.",
        );
    }
}

/// `attrs`, `states` and `<tree>` in a view.
pub fn view_attribute(checker: &mut Checker, name: &str, line: u32) {
    checker.fact(
        RULE,
        line,
        format!("`{name}` in a view was removed; Odoo 20 refuses to install this view."),
        "Write the condition directly in `invisible`, `readonly` or `required`.",
    );
}

pub fn tree_view(checker: &mut Checker, line: u32) {
    checker.fact(
        RULE,
        line,
        "The view type `tree` does not exist in Odoo 20.".to_owned(),
        "Use `list`.",
    );
}

/// Models for access rights that `ir.access` replaced.
pub fn access_model(checker: &mut Checker, model: &str, line: u32) -> bool {
    let is_old = matches!(model, "ir.model.access" | "ir.rule");
    if is_old {
        checker.fact(
            RULE,
            line,
            format!("Model `{model}` does not exist in Odoo 20; `ir.access` replaced it."),
            "Move the rights to `security/ir.access.csv`, with the columns id, name, model_id, \
             group_id/id, operation (letters of `crud`) and domain.",
        );
    }
    is_old
}
