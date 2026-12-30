//! Hints in Python, following the "sweep for" table of the `odoo-security` skill
//! and the performance rules of `odoo-guidelines`.

use std::sync::LazyLock;

use regex::Regex;
use tree_sitter::Node;

use crate::checks::tree::{self, Language, arguments, field, line, text};

use super::Match;

/// Methods of every model. Overriding one does not open anything new.
const ORM_METHODS: [&str; 24] = [
    "action_archive",
    "action_unarchive",
    "copy",
    "copy_data",
    "create",
    "default_get",
    "export_data",
    "fields_get",
    "get_view",
    "get_views",
    "init",
    "load",
    "message_post",
    "name_create",
    "name_search",
    "onchange",
    "read",
    "search",
    "search_count",
    "search_fetch",
    "search_read",
    "unlink",
    "web_read",
    "write",
];

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("patterns are tested")
}

/// The start of an SQL statement inside a Python string. "Select a file" with a
/// capital is English.
static SQL: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"(?x) ^[a-zA-Z]*["']+\s*(?:
            (?:SELECT|select)\s
            | (?:INSERT|insert)\s+(?:INTO|into)\s
            | (?:UPDATE|update)\s+\S+\s+(?:SET|set)\s
            | (?:DELETE|delete)\s+(?:FROM|from)\s
            | (?:WITH|with)\s+\S+\s+(?:AS|as)\s
            | (?:CREATE|create|ALTER|alter|DROP|drop)\s+(?:TABLE|table|VIEW|view|INDEX|index|OR|or)\s
        )"#,
    )
});

/// Names that hold a secret.
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)(?:^|_)(?:token|secret|password|passwd|signature|hmac|digest|api_?key|access_key)$")
});

/// Objects that are not records, although they have `search` or `write`.
static NOT_RECORDS: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)(?:^|[._])(?:re|regex|pattern|f|fp|fh|file|out|output|stream|buffer|writer|sheet|worksheet|zip\w*|archive|stdin|stdout|stderr|socket|connection|response)(?:\(.*)?$",
    )
});

/// Texts and logs that grow for as long as a record exists.
const GROWING: [&str; 4] = [
    "message_ids",
    "message_follower_ids",
    "website_message_ids",
    "tracking_value_ids",
];

pub fn find(content: &[u8]) -> Vec<Match> {
    let Some(tree) = tree::parse(Language::Python, content) else {
        return Vec::new();
    };
    let mut matches = Vec::new();
    tree::walk(&tree, |node, parents| {
        let mut add = |rule| matches.push(Match::new(rule, line(node)));
        match node.kind() {
            "call" => {
                if let Some(rule) = call(node, content) {
                    add(rule);
                }
                if is_dynamic_sql_call(node, content) {
                    add("security/sql");
                }
                if is_query(node, content)
                    && let Some(cause) = repeated_by(node, parents, content)
                {
                    matches.push(Match {
                        cause: Some(cause),
                        ..Match::new("performance/query-in-loop", line(node))
                    });
                }
            }
            // Also finds a query that is built first and executed later.
            "binary_operator" | "string" if is_built(node, content) && is_sql(node, content) => {
                add("security/sql");
            }
            "keyword_argument"
                if field(node, "name", content) == "csrf"
                    && field(node, "value", content) == "False" =>
            {
                add("security/csrf");
            }
            "comparison_operator" if compares_secret(node, content) => add("security/timing"),
            "function_definition" if is_exposed(node, parents, content) => {
                add("security/public-method");
            }
            "default_parameter" | "typed_default_parameter" if has_mutable_value(node, content) => {
                add("correctness/mutable-default");
            }
            "except_clause" if is_broad(node, content) => add("correctness/broad-except"),
            "attribute" if GROWING.contains(&field(node, "attribute", content)) => {
                // Writing to it does not read it.
                let is_target = parents.last().is_some_and(|parent| {
                    parent.kind() == "assignment"
                        && parent.child_by_field_name("left") == Some(node)
                });
                if !is_target {
                    add("performance/large-x2many");
                }
            }
            "subscript" if takes_a_few(node, content) => add("performance/large-x2many"),
            _ => {}
        }
    });
    matches
}

/// The object and the name of a called function. A plain name has no object.
fn called<'a>(call: Node, content: &'a [u8]) -> (&'a str, &'a str) {
    let Some(function) = call.child_by_field_name("function") else {
        return ("", "");
    };
    match function.kind() {
        "attribute" => (
            field(function, "object", content),
            field(function, "attribute", content),
        ),
        "identifier" => ("", text(function, content)),
        _ => ("", ""),
    }
}

fn call(node: Node, content: &[u8]) -> Option<&'static str> {
    let first = arguments(node).first().copied();
    let is_cursor = |object: &str| {
        let name = object.rsplit('.').next().unwrap_or(object);
        matches!(name, "cr" | "_cr" | "cursor")
    };
    match called(node, content) {
        (object, "sudo" | "with_user") if !object.is_empty() => Some("security/sudo"),
        ("", "eval" | "exec") | (_, "safe_eval") => Some("security/eval"),
        ("pickle" | "cPickle" | "dill", _) => Some("security/pickle"),
        ("", "open") => Some("security/open"),
        (_, "Markup") if !first.is_none_or(is_literal) => Some("security/markup"),
        ("", "getattr" | "setattr") => {
            let name = arguments(node).get(1).copied();
            (!name.is_none_or(is_literal)).then_some("security/getattr")
        }
        (object, "commit") if is_cursor(object) => Some("correctness/commit"),
        ("", "len") => first
            .is_some_and(|value| is_x2many(value, content))
            .then_some("performance/large-x2many"),
        _ => None,
    }
}

/// A fixed text: no values are filled in.
fn is_literal(node: Node) -> bool {
    let mut cursor = node.walk();
    match node.kind() {
        "string" => !node
            .named_children(&mut cursor)
            .any(|part| part.kind() == "interpolation"),
        "concatenated_string" => node
            .named_children(&mut cursor)
            .all(|part| part.kind() == "comment" || is_literal(part)),
        "parenthesized_expression" => node.named_child(0).is_some_and(is_literal),
        _ => false,
    }
}

/// A text that is put together from parts: `+`, `%`, `.format()` or f-string.
fn is_built(node: Node, content: &[u8]) -> bool {
    let mut cursor = node.walk();
    match node.kind() {
        "string" => !is_literal(node),
        "concatenated_string" => !is_literal(node),
        "parenthesized_expression" => node
            .named_child(0)
            .is_some_and(|inner| is_built(inner, content)),
        "binary_operator" => {
            matches!(field(node, "operator", content), "+" | "%")
                && node
                    .named_children(&mut cursor)
                    .any(|side| !is_literal(side))
        }
        "call" => called(node, content).1 == "format",
        _ => false,
    }
}

fn is_sql(node: Node, content: &[u8]) -> bool {
    SQL.is_match(text(node, content).trim_start_matches(['(', ' ', '\n']))
}

fn is_dynamic_sql_call(node: Node, content: &[u8]) -> bool {
    let (object, name) = called(node, content);
    if name == "format" {
        return SQL.is_match(object.trim_start_matches(['(', ' ', '\n']));
    }
    let takes_sql = matches!(name, "execute" | "executemany" | "execute_values" | "SQL");
    takes_sql
        && arguments(node)
            .first()
            // The SQL text itself already matches.
            .is_some_and(|&query| is_built(query, content) && !is_sql(query, content))
}

/// A call that sends at least one query to the database.
fn is_query(node: Node, content: &[u8]) -> bool {
    let (object, name) = called(node, content);
    if object.is_empty() || object == "super()" || NOT_RECORDS.is_match(object) {
        return false;
    }
    match name {
        "search_count" | "search_read" | "search_fetch" | "_read_group" | "create" => true,
        // `re.search('a', text)` and `file.write('text')` start with a text.
        "search" | "write" => arguments(node)
            .first()
            .is_some_and(|first| !matches!(first.kind(), "string" | "concatenated_string")),
        _ => false,
    }
}

/// Line of the loop that runs this node more than once.
fn repeated_by(node: Node, parents: &[Node], content: &[u8]) -> Option<u32> {
    let mut child = node;
    for (index, &parent) in parents.iter().enumerate().rev() {
        let is_part = |name| parent.child_by_field_name(name) == Some(child);
        let repeats = match parent.kind() {
            "for_statement" => is_part("body"),
            "while_statement" => is_part("body") || is_part("condition"),
            "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension"
            | "generator_expression" => {
                // The first source is read once, everything else for each item.
                let mut cursor = parent.walk();
                let first = parent
                    .named_children(&mut cursor)
                    .find(|part| part.kind() == "for_in_clause");
                first != Some(child)
            }
            // `records.filtered(lambda r: ...)` calls the function per record.
            "lambda" => {
                let list = index.checked_sub(1).map(|at| parents[at]);
                let call = index.checked_sub(2).map(|at| parents[at]);
                return call
                    .filter(|_| list.is_some_and(|list| list.kind() == "argument_list"))
                    .filter(|call| is_per_record(*call, content))
                    .map(line);
            }
            "function_definition" | "class_definition" => return None,
            _ => false,
        };
        if repeats {
            return Some(line(parent));
        }
        child = parent;
    }
    None
}

fn is_per_record(call: Node, content: &[u8]) -> bool {
    matches!(called(call, content).1, "filtered" | "mapped" | "sorted")
}

fn is_x2many(node: Node, content: &[u8]) -> bool {
    node.kind() == "attribute" && field(node, "attribute", content).ends_with("_ids")
}

/// `record.line_ids[:1]`, also after `sorted` or `filtered`.
fn takes_a_few(node: Node, content: &[u8]) -> bool {
    let Some(mut value) = node.child_by_field_name("value") else {
        return false;
    };
    let index = node.child_by_field_name("subscript");
    if !index.is_some_and(|index| matches!(index.kind(), "slice" | "integer" | "unary_operator")) {
        return false;
    }
    while value.kind() == "call" && matches!(called(value, content).1, "sorted" | "filtered") {
        let object = value
            .child_by_field_name("function")
            .and_then(|function| function.child_by_field_name("object"));
        let Some(object) = object else {
            return false;
        };
        value = object;
    }
    is_x2many(value, content)
}

fn compares_secret(node: Node, content: &[u8]) -> bool {
    let mut cursor = node.walk();
    let is_equality = node
        .children_by_field_name("operators", &mut cursor)
        .any(|operator| matches!(operator.kind(), "==" | "!="));
    let mut cursor = node.walk();
    let sides: Vec<Node> = node.named_children(&mut cursor).collect();
    let is_secret = |side: &Node| {
        let name = match side.kind() {
            "identifier" => text(*side, content),
            "attribute" => field(*side, "attribute", content),
            "subscript" => field(*side, "subscript", content).trim_matches(['"', '\'']),
            _ => return false,
        };
        SECRET.is_match(name)
    };
    // `token == None` and `token == ''` only test whether there is one.
    let is_trivial = |side: &Node| {
        matches!(side.kind(), "none" | "true" | "false" | "integer")
            || matches!(text(*side, content), "''" | "\"\"")
            || is_constant(*side, content)
    };
    is_equality && sides.iter().any(is_secret) && !sides.iter().any(is_trivial)
}

/// `token == NAME`: a kind of token, as in a tokenizer.
fn is_constant(node: Node, content: &[u8]) -> bool {
    let name = text(node, content);
    node.kind() == "identifier" && !SECRET.is_match(name) && name == name.to_uppercase()
}

/// A method of a model that anyone who is logged in can call from outside.
fn is_exposed(node: Node, parents: &[Node], content: &[u8]) -> bool {
    let name = field(node, "name", content);
    if name.starts_with('_') || ORM_METHODS.contains(&name) {
        return false;
    }
    let mut parents = parents.iter().rev().copied().peekable();
    if let Some(decorated) = parents.next_if(|parent| parent.kind() == "decorated_definition") {
        let mut cursor = decorated.walk();
        let is_closed = decorated.named_children(&mut cursor).any(|part| {
            part.kind() == "decorator"
                && matches!(
                    text(part, content).trim_start_matches('@').trim(),
                    "api.private" | "private" | "staticmethod" | "classmethod" | "property"
                )
        });
        if is_closed {
            return false;
        }
    }
    let Some(class) = parents
        .nth(1)
        .filter(|class| class.kind() == "class_definition")
    else {
        return false;
    };
    let bases = field(class, "superclasses", content);
    ["Model", "TransientModel", "AbstractModel"]
        .iter()
        .any(|base| {
            bases
                .trim_matches(['(', ')'])
                .split(',')
                .any(|given| given.trim().rsplit('.').next() == Some(base))
        })
}

fn has_mutable_value(node: Node, content: &[u8]) -> bool {
    node.child_by_field_name("value")
        .is_some_and(|value| match value.kind() {
            "list" | "dictionary" | "set" => true,
            "call" => matches!(called(value, content), ("", "list" | "dict" | "set")),
            _ => false,
        })
}

/// Catches everything and does not raise again.
fn is_broad(node: Node, content: &[u8]) -> bool {
    let mut cursor = node.walk();
    let parts: Vec<Node> = node
        .named_children(&mut cursor)
        .filter(|part| part.kind() != "comment")
        .collect();
    let Some((body, caught)) = parts.split_last() else {
        return false;
    };
    let is_wide = caught.is_empty()
        || caught.iter().any(|part| {
            text(*part, content)
                .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '.')
                .any(|name| matches!(name, "Exception" | "BaseException"))
        });
    let mut cursor = body.walk();
    is_wide
        && !body
            .named_children(&mut cursor)
            .any(|statement| statement.kind() == "raise_statement")
}

#[cfg(test)]
mod tests {
    use super::super::tests::found;

    fn check(rule: &str, samples: &[(&str, &str)]) {
        for (bad, good) in samples {
            let matches = found("a.py", bad);
            assert!(
                matches.iter().any(|m| m.ends_with(rule)),
                "{bad}\n{matches:?}"
            );
            let matches = found("a.py", good);
            assert!(
                !matches.iter().any(|m| m.ends_with(rule)),
                "{good}\n{matches:?}"
            );
        }
    }

    #[test]
    fn sql() {
        let good = "cr.execute('SELECT a FROM b WHERE c = %s', [c])";
        check(
            "security/sql",
            &[
                ("cr.execute('SELECT a FROM b WHERE c = %s' % c)", good),
                ("cr.execute(f'SELECT a FROM {b}')", "cr.execute(query)"),
                ("cr.execute('SELECT a FROM ' + b)", "x = 'Select ' + b"),
                (
                    "q = 'DELETE FROM b WHERE c = {}'.format(c)",
                    "q = 'Delete {}'.format(c)",
                ),
                ("q = f\"\"\"\n  UPDATE b SET c = {d}\"\"\"", "q = f'b {c}'"),
                ("SQL(f'a = {b}')", "SQL('a = %s', b)"),
            ],
        );
    }

    #[test]
    fn security_calls() {
        check(
            "security/sudo",
            &[
                ("a.sudo().write(b)", "sudo(a)"),
                ("a.with_user(b).c()", "a.with_context(b).c()"),
            ],
        );
        check(
            "security/eval",
            &[
                ("eval(a)", "ast.literal_eval(a)"),
                ("exec(a)", "cr.exec(a)"),
                ("tools.safe_eval(a)", "model.eval(a)"),
            ],
        );
        check("security/pickle", &[("pickle.loads(a)", "json.loads(a)")]);
        check("security/open", &[("open(a)", "file_open(a)")]);
        check(
            "security/markup",
            &[
                ("Markup(f'<b>{a}</b>')", "Markup('<b>%s</b>') % a"),
                ("Markup(a)", "Markup('<b>' '</b>')"),
                ("markupsafe.Markup('<b>' + a)", "Markup()"),
            ],
        );
        check(
            "security/getattr",
            &[("getattr(a, b)", "getattr(a, 'b', None)")],
        );
        check(
            "security/csrf",
            &[(
                "@http.route('/a', csrf=False)\ndef a(self): pass",
                "@http.route('/a', csrf=True)\ndef a(self): pass",
            )],
        );
    }

    #[test]
    fn timing() {
        check(
            "security/timing",
            &[
                ("a = token == b", "a = consteq(token, b)"),
                ("a = b != rec.access_token", "a = rec.token_type == b"),
                ("a = post['signature'] == b", "a = post['signature'] == ''"),
                ("a = api_key == b", "a = api_key is None"),
                ("a = API_KEY == b", "a = token == OP"),
            ],
        );
    }

    #[test]
    fn public_methods() {
        let class = |method: &str| format!("class A(models.Model):\n    {method}\n");
        let run = |method: &str| found("a.py", &class(method));
        assert_eq!(run("def pay(self): pass"), ["2 security/public-method"]);
        assert_eq!(
            run("@api.model\n    def pay(self): pass"),
            ["3 security/public-method"]
        );
        for good in [
            "def _pay(self): pass",
            "def write(self, vals): pass",
            "@api.private\n    def pay(self): pass",
            "@staticmethod\n    def pay(): pass",
            "def _pay(self):\n        def inner(): pass",
        ] {
            assert!(run(good).is_empty(), "{good}");
        }
        assert!(found("a.py", "class A(Controller):\n    def pay(self): pass\n").is_empty());
        assert!(found("a.py", "def pay(self): pass\n").is_empty());
    }

    #[test]
    fn query_in_loop() {
        check(
            "performance/query-in-loop",
            &[
                (
                    "for a in b:\n    if a:\n        c.search([('d', '=', a)])",
                    "for a in c.search([('d', '=', 1)]):\n    a.x()",
                ),
                (
                    "while a:\n    env['b'].create(c)",
                    "for a in b:\n    c.append(a)\nenv['b'].create(c)",
                ),
                (
                    "for a in b:\n    a.write({'c': 1})",
                    "for a in b:\n    file.write(a)",
                ),
                (
                    "x = [c.search_count(d) for a in b]",
                    "x = [a for a in c.search(d)]",
                ),
                (
                    "x = b.filtered(lambda a: c._read_group(a))",
                    "x = b.browse(lambda a: c._read_group(a))",
                ),
                (
                    "for a in b:\n    c.search(d)",
                    "for a in b:\n    re.search('c', a)",
                ),
                (
                    "for a in b:\n    for c in d.search(a):\n        pass",
                    "for a in b:\n    def f():\n        d.search(a)",
                ),
            ],
        );
        assert_eq!(
            found("a.py", "for a in b:\n    a.write(c)\n"),
            ["2 performance/query-in-loop"]
        );
    }

    #[test]
    fn large_x2many() {
        check(
            "performance/large-x2many",
            &[
                ("x = len(a.loan_ids)", "x = len(ids)"),
                ("x = a.loan_ids.sorted('id')[:1]", "x = a.loan_ids.ids"),
                ("x = a.loan_ids[-1]", "x = a['loan_ids']"),
                ("x = a.message_ids", "a.message_ids = x"),
            ],
        );
    }

    #[test]
    fn correctness() {
        check(
            "correctness/commit",
            &[
                ("self.env.cr.commit()", "session.commit()"),
                ("cr.commit()", "cr.flush()"),
            ],
        );
        check(
            "correctness/mutable-default",
            &[
                ("def f(a=[]): pass", "def f(a=()): pass"),
                ("def f(a: dict = {}): pass", "def f(a: dict = None): pass"),
                ("def f(a=dict()): pass", "def f(a=int()): pass"),
            ],
        );
        check(
            "correctness/broad-except",
            &[
                (
                    "try:\n    a()\nexcept:\n    pass",
                    "try:\n    a()\nexcept ValueError:\n    pass",
                ),
                (
                    "try:\n    a()\nexcept Exception as e:\n    b(e)",
                    "try:\n    a()\nexcept Exception:\n    b()\n    raise",
                ),
                (
                    "try:\n    a()\nexcept (A, Exception):\n    pass",
                    "try:\n    a()\nexcept (A, MyException):\n    pass",
                ),
            ],
        );
    }
}
