//! Numbers and names the way the pages show them. Templates give references,
//! other code gives values; `Borrow` takes both.

use std::borrow::Borrow;
use std::path::Path;

/// `31400` as `31,400`.
pub fn number(value: impl Borrow<u64>) -> String {
    let digits = value.borrow().to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

pub fn duration(ms: impl Borrow<u64>) -> String {
    match *ms.borrow() {
        ms @ 0..1_000 => format!("{ms} ms"),
        ms @ 1_000..60_000 => format!("{}.{} s", ms / 1000, ms % 1000 / 100),
        ms => format!("{} min {} s", ms / 60_000, ms / 1000 % 60),
    }
}

/// As in `odwarden stats`.
pub fn cost(dollars: impl Borrow<f64>) -> String {
    format!("${:.4}", dollars.borrow())
}

pub fn count(value: impl Borrow<u32>, name: &str) -> String {
    let value = *value.borrow();
    let plural = if value == 1 { "" } else { "s" };
    format!("{} {name}{plural}", number(u64::from(value)))
}

/// The folder of a project, without the way to it.
pub fn project(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

pub fn check(name: &str) -> &str {
    match name {
        "security" => "Security",
        "performance" => "Performance and ORM",
        "guidelines" => "Guidelines and logic",
        "verification" => "Verification",
        other => other,
    }
}

pub fn result(name: &str) -> &str {
    match name {
        "blocked" => "Blocked",
        "warning" => "Warning",
        "passed" => "Passed",
        "stopped" => "Stopped",
        other => other,
    }
}

/// The end of an address: `?a=1&b=2`, without empty values.
pub fn query(parts: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (name, value) in parts.iter().filter(|(_, value)| !value.is_empty()) {
        out.push(if out.is_empty() { '?' } else { '&' });
        out.push_str(name);
        out.push('=');
        for byte in value.bytes() {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                out.push(byte.into());
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_easy_to_read() {
        assert_eq!(number(0_u64), "0");
        assert_eq!(number(999_u64), "999");
        assert_eq!(number(31_400_u64), "31,400");
        assert_eq!(number(1_234_567_u64), "1,234,567");
        assert_eq!(duration(850), "850 ms");
        assert_eq!(duration(18_250), "18.2 s");
        assert_eq!(duration(65_000), "1 min 5 s");
    }

    #[test]
    fn addresses_are_encoded() {
        assert_eq!(query(&[("a", ""), ("b", "x y&/é")]), "?b=x%20y%26%2F%C3%A9");
        assert_eq!(query(&[]), "");
    }
}
