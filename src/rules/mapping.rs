//! Which sections of the skills apply to a file. This follows the tables in the
//! skills themselves.
//!
//! Left out on purpose are the sections about comments and formatting, because
//! OdWarden does not report style, and `odoo-git` and `odoo-stable-policy`,
//! which are not about ordinary development of a module.

use std::path::Path;

use serde::Serialize;

use crate::checks::is_third_party;

/// One question to the AI. Separate ones show the tokens per kind of check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Pass {
    Security,
    Performance,
    Guidelines,
}

impl Pass {
    pub const ALL: [Self; 3] = [Self::Security, Self::Performance, Self::Guidelines];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Security => "security",
            Self::Performance => "performance",
            Self::Guidelines => "guidelines",
        }
    }

    /// The pass that looks at a hint.
    pub fn of_hint(rule: &str) -> Self {
        match rule.split('/').next() {
            Some("security" | "template") => Self::Security,
            Some("performance") => Self::Performance,
            _ => Self::Guidelines,
        }
    }
}

const SECURITY: [&str; 15] = [
    "odoo-security/access-control",
    "odoo-security/field-level-access",
    "odoo-security/default-to-private-methods",
    "odoo-security/use-the-orm-parameterize-sql",
    "odoo-security/domain-injection",
    "odoo-security/dont-over-sudo",
    "odoo-security/routes-auth-post-csrf",
    "odoo-security/prevent-xss-escape-on-the-way-into-the-dom",
    "odoo-security/open-files-with-file_open-not-open",
    "odoo-security/eval-is-evil",
    "odoo-security/dont-return-complex-objects-from-model-methods",
    "odoo-security/getattrsetattr-are-not-your-friends",
    "odoo-security/never-pickle",
    "odoo-security/timing-attacks",
    "odoo-security/mutable-default-arguments",
];
const ACCESS: [&str; 3] = [
    "odoo-security/access-control",
    "odoo-security/field-level-access",
    "odoo-guidelines/security/access-rights",
];
const MARKUP: [&str; 3] = [
    "odoo-security/routes-auth-post-csrf",
    "odoo-security/prevent-xss-escape-on-the-way-into-the-dom",
    "odoo-security/eval-is-evil",
];
const PERFORMANCE: [&str; 13] = [
    "odoo-guidelines/performance/batch-orm-calls",
    "odoo-guidelines/performance/use-search_fetch-when-the-domain-and-the-rules-are-simple",
    "odoo-guidelines/performance/do-not-read-an-x2many-that-grows-without-bound",
    "odoo-guidelines/performance/performance-conventions",
    "odoo-guidelines/orm/recordsets-domains-and-context",
    "odoo-guidelines/orm/computes-onchange-and-constraints",
    "odoo-guidelines/orm/end-_order-on-a-unique-field",
    "odoo-guidelines/orm/methods-and-extension-points",
    "odoo-guidelines/orm/set-a-state-never-flip-it",
    "odoo-guidelines/orm/transactions-and-exceptions",
    "odoo-guidelines/orm/raw-sql-flush-invalidate-recompute",
    "odoo-guidelines/overrides/call-super-in-an-override-change-only-what-differs",
    "odoo-guidelines/overrides/put-what-every-path-needs-in-create-write-or-apiondelete",
];
const PYTHON: [&str; 6] = [
    "odoo-guidelines/python/imports",
    "odoo-guidelines/python/naming-and-model-layout",
    "odoo-guidelines/python/translate-only-static-literals",
    "odoo-guidelines/fields/fields",
    "odoo-guidelines/architecture/put-code-in-the-module-that-owns-its-concern",
    "odoo-review/code-the-diff-never-shows",
];
const PYTHON_TESTS: [&str; 6] = [
    "odoo-guidelines/tests/tests",
    "odoo-guidelines/tests/freeze-the-cursor-time-with-mock_datetime_and_now",
    "odoo-guidelines/tests/check-a-json-rpc-call-by-its-result-never-by-its-status",
    "odoo-guidelines/tests/run-the-postcommit-hooks-a-test-depends-on",
    "odoo-guidelines/tests/clear-the-cache-before-acting-as-a-restricted-user",
    "odoo-guidelines/tests/assert-only-on-the-records-the-test-created",
];
const XML: [&str; 2] = [
    "odoo-guidelines/xml/views-actions-and-data-records",
    "odoo-guidelines/xml/anchor-view-inheritance-on-names-never-on-position",
];
const JAVASCRIPT: [&str; 8] = [
    "odoo-web-guidelines/javascript/organize-files-by-feature-not-by-type",
    "odoo-web-guidelines/javascript/end-a-sort-comparator-on-a-unique-key",
    "odoo-web-guidelines/javascript/batch-rpcs",
    "odoo-web-guidelines/javascript/avoid-getters",
    "odoo-web-guidelines/javascript/avoid-patching-javascript-code",
    "odoo-web-guidelines/javascript/use-window-members-directly-not-the-browser-object",
    "odoo-web-guidelines/javascript/use-the-owl-3-hooks-not-the-owl-2-compatibility-ones",
    "odoo-web-guidelines/javascript/order-concurrent-calls-with-the-concurrency-helpers",
];
const JAVASCRIPT_TESTS: [&str; 2] = [
    "odoo-web-guidelines/tests/pair-every-absence-check-with-a-positive-one",
    "odoo-web-guidelines/tests/freeze-the-time-when-a-test-meets-a-timer",
];
const TEMPLATES: &str =
    "odoo-web-guidelines/templates/give-every-icon-roleimg-and-a-label-or-aria-hidden";
const SCSS: &str = "odoo-web-guidelines/scss/scss-and-css";
const ASSETS: &str = "odoo-web-guidelines/assets/assets";
const MANIFEST: &str = "odoo-guidelines/manifest/manifest";
const STRUCTURE: &str = "odoo-guidelines/module_structure/module-structure-and-file-naming";
const CONTROLLERS: &str = "odoo-guidelines/controllers/controllers";
const REPORTS: &str = "odoo-guidelines/reports/qweb-pdf-reports";
const MERITS: &str = "odoo-review/merits-checks";

/// The sections for one file, per pass. There is always at least one.
pub fn sections(path: &Path) -> Vec<(Pass, &'static str)> {
    use Pass::{Guidelines, Performance, Security};
    let mut found: Vec<(Pass, &'static str)> = Vec::new();
    let mut add = |pass: Pass, ids: &[&'static str]| found.extend(ids.iter().map(|id| (pass, *id)));
    let has = |folder: &str| {
        let mut parents = path.iter().rev().skip(1);
        parents.any(|part| part == folder)
    };
    let kind = extension(path);
    let is_script = matches!(kind.as_str(), "js" | "mjs" | "ts");
    let is_style = matches!(kind.as_str(), "scss" | "css" | "less" | "sass");
    if is_third_party(path) {
        add(Guidelines, &[ASSETS]);
    } else if is_script && has("tests") {
        add(Guidelines, &JAVASCRIPT_TESTS);
        add(Guidelines, &[MERITS]);
    } else if is_script {
        add(Security, &MARKUP);
        add(Guidelines, &JAVASCRIPT);
        add(Guidelines, &[MERITS]);
    } else if is_style {
        add(Guidelines, &[SCSS]);
    } else if has("static") && kind == "xml" {
        add(Security, &MARKUP);
        add(Guidelines, &[TEMPLATES, MERITS]);
    } else if has("static") {
        add(Guidelines, &[ASSETS]);
    } else if path
        .file_name()
        .is_some_and(|name| name == "__manifest__.py")
    {
        add(Guidelines, &[MANIFEST, STRUCTURE]);
    } else if kind == "py" && has("tests") {
        add(Guidelines, &PYTHON_TESTS);
        add(Guidelines, &[MERITS]);
    } else if kind == "py" {
        add(Security, &SECURITY);
        add(Performance, &PERFORMANCE);
        add(Guidelines, &PYTHON);
        add(Guidelines, &[MERITS]);
        if has("controllers") {
            add(Guidelines, &[CONTROLLERS]);
        }
        if has("report") || has("reports") {
            add(Guidelines, &[REPORTS]);
        }
    } else if kind == "xml" || kind == "csv" {
        add(Security, &ACCESS);
        if kind == "xml" {
            add(Security, &MARKUP);
        }
        add(Guidelines, &XML);
        if has("report") || has("reports") {
            add(Guidelines, &[REPORTS]);
        }
    } else {
        add(Guidelines, &[STRUCTURE, MERITS]);
    }
    found
}

/// Whether there is something to review in this file. Texts, translations,
/// pictures and copied libraries cannot fail.
pub fn is_reviewed(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    !is_third_party(path)
        && !name.starts_with('.')
        && !matches!(
            extension(path).as_str(),
            "" | "md" | "rst" | "txt" | "po" | "pot" | "svg" | "lock" | "patch" | "diff" | "log"
        )
}

/// Whether a pass can find something in this file. Python is always relevant
/// for security, because every public method can be called from outside.
pub fn is_relevant(pass: Pass, path: &Path, content: &str) -> bool {
    if pass != Pass::Security || extension(path) == "py" {
        return true;
    }
    let words: &[&str] = match extension(path).as_str() {
        "xml" => &[
            "<template",
            "t-",
            "ir.access",
            "ir.rule",
            "ir.model.access",
            "group",
            "eval",
            "code",
            "csrf",
            "token",
            "password",
            "url",
        ],
        "csv" => &["ir.access", "perm_", "group", "operation"],
        _ => &[
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "markup",
            "eval",
            "Function",
            "write",
            "href",
            "location",
            "token",
            "password",
            "postMessage",
            "rpc",
            "sudo",
        ],
    };
    // An access file is recognized by its name.
    path.to_string_lossy().contains("access") || words.iter().any(|word| content.contains(word))
}

fn extension(path: &Path) -> String {
    crate::checks::extension(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Pack;

    const PATHS: [&str; 24] = [
        "sale/__manifest__.py",
        "sale/__init__.py",
        "sale/models/order.py",
        "sale/controllers/main.py",
        "sale/report/order.py",
        "sale/tests/test_order.py",
        "sale/wizard/a.xml",
        "sale/views/order.xml",
        "sale/report/order.xml",
        "sale/security/ir.access.csv",
        "sale/data/data.csv",
        "sale/i18n/fr.po",
        "sale/static/src/a.js",
        "sale/static/src/a.xml",
        "sale/static/src/a.scss",
        "sale/static/tests/a.test.js",
        "sale/static/lib/b/b.js",
        "sale/static/description/icon.svg",
        "sale/static/src/a.json",
        "README.md",
        "LICENSE",
        ".github/workflows/ci.yml",
        "tools/run.sh",
        "strange.\u{fffd}",
    ];

    #[test]
    fn every_file_has_a_section_and_every_section_exists() {
        let pack = Pack::shipped().unwrap();
        for path in PATHS {
            let sections = sections(Path::new(path));
            assert!(!sections.is_empty(), "{path}");
            for (_, id) in sections {
                assert!(pack.section(id).is_some(), "{id}");
            }
        }
    }

    #[test]
    fn the_folder_and_the_type_decide() {
        let has = |path: &str, id: &str| {
            let sections = sections(Path::new(path));
            sections.iter().any(|(_, found)| *found == id)
        };
        assert!(has("a/controllers/main.py", CONTROLLERS));
        assert!(!has("a/models/main.py", CONTROLLERS));
        assert!(has("a/security/ir.access.csv", ACCESS[2]));
        assert!(has("a/tests/test_a.py", PYTHON_TESTS[0]));
        assert!(!has("a/tests/test_a.py", SECURITY[0]));
        assert!(has("a/static/src/a.xml", TEMPLATES));
        assert!(!has("a/views/a.xml", TEMPLATES));
    }

    #[test]
    fn passes_without_work_are_skipped() {
        let security = |path: &str, text: &str| is_relevant(Pass::Security, Path::new(path), text);
        assert!(security("a.py", ""));
        assert!(!security("a/views/a.xml", "<field name=\"name\"/>"));
        assert!(security("a/views/a.xml", "<p t-out=\"x\"/>"));
        assert!(!security("a/static/src/a.js", "const a = 1;"));
        assert!(security("a/static/src/a.js", "el.innerHTML = a;"));
        assert!(security("a/security/ir.access.csv", ""));
        assert!(!is_reviewed(Path::new("README.md")));
        assert!(!is_reviewed(Path::new("a/static/lib/x.js")));
        assert!(is_reviewed(Path::new("a/models/a.py")));
    }
}
