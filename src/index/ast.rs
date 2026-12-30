//! Small helpers for reading Python syntax trees.

use ruff_python_ast::{Expr, ExprCall, Stmt};

/// The value of a string that is written directly in the code.
pub fn text(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::StringLiteral(string) => Some(string.value.to_str()),
        _ => None,
    }
}

/// The elements of a list, tuple or set.
pub fn elements(expr: &Expr) -> Option<&[Expr]> {
    match expr {
        Expr::List(list) => Some(&list.elts),
        Expr::Tuple(tuple) => Some(&tuple.elts),
        Expr::Set(set) => Some(&set.elts),
        _ => None,
    }
}

/// One string, or a list of strings. `None` when a part is not a plain string.
pub fn texts(expr: &Expr) -> Option<Vec<&str>> {
    match elements(expr) {
        Some(parts) => parts.iter().map(text).collect(),
        None => text(expr).map(|text| vec![text]),
    }
}

/// `x` in `x` and in `a.x`.
pub fn last_name(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Name(name) => Some(name.id.as_str()),
        Expr::Attribute(attribute) => Some(attribute.attr.as_str()),
        _ => None,
    }
}

/// The names and the value of `name = value`, `name: type = value` and
/// `name = other = value`.
pub fn assignments(stmt: &Stmt) -> impl Iterator<Item = (&str, &Expr)> {
    let (targets, value) = match stmt {
        Stmt::Assign(assign) => (assign.targets.as_slice(), Some(&*assign.value)),
        Stmt::AnnAssign(assign) => (
            std::slice::from_ref(&*assign.target),
            assign.value.as_deref(),
        ),
        _ => (&[][..], None),
    };
    targets.iter().filter_map(move |target| match target {
        Expr::Name(name) => Some((name.id.as_str(), value?)),
        _ => None,
    })
}

const RELATIONAL: [&str; 3] = ["Many2one", "One2many", "Many2many"];

/// The type of the field that this expression defines, such as `Many2one`.
pub fn field_kind(value: &Expr) -> Option<(&str, &ExprCall)> {
    let Expr::Call(call) = value else {
        return None;
    };
    let kind = last_name(&call.func)?;
    let is_field = match &*call.func {
        Expr::Attribute(attribute) => last_name(&attribute.value) == Some("fields"),
        _ => RELATIONAL.contains(&kind),
    };
    is_field.then_some((kind, call))
}

pub fn is_relational(kind: &str) -> bool {
    RELATIONAL.contains(&kind)
}
