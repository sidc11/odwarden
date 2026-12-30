//! Finds the real name that is closest to a wrong one.

/// The closest name, when it is close enough to be the one that was meant.
pub fn closest<'a>(wrong: &str, names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let limit = (wrong.chars().count() / 4).clamp(1, 4);
    names
        .filter(|name| !name.is_empty() && *name != wrong)
        .filter_map(|name| {
            // `partner` for `partner_id` is a common mistake.
            let is_relation =
                |short: &str, long: &str| matches!(long.strip_prefix(short), Some("_id" | "_ids"));
            if is_relation(wrong, name) || is_relation(name, wrong) {
                return Some((1, name));
            }
            Some((distance(wrong, name, limit)?, name))
        })
        .min()
        .map(|(_, name)| name)
}

/// The number of letters to add, remove, change or swap; `None` over the limit.
fn distance(a: &str, b: &str, limit: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > limit * 4 {
        return None;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > limit {
        return None;
    }
    let mut before = vec![0; b.len() + 1];
    let mut above: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let same = a[i - 1] == b[j - 1];
            row[j] = (above[j - 1] + usize::from(!same))
                .min(above[j] + 1)
                .min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        if row.iter().min().is_some_and(|least| *least > limit) {
            return None;
        }
        before = std::mem::replace(&mut above, row);
    }
    Some(above[b.len()]).filter(|distance| *distance <= limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_mistakes_are_recognized() {
        let names = ["partner_id", "product_id", "name", "state", "amount_total"];
        let find = |wrong| closest(wrong, names.into_iter());
        assert_eq!(find("partner_ids"), Some("partner_id"));
        assert_eq!(find("partner"), Some("partner_id"));
        assert_eq!(find("amuont_total"), Some("amount_total"));
        assert_eq!(find("total_amount"), None);
        assert_eq!(find("customer_reference"), None);
        assert_eq!(find("x"), None);
        assert_eq!(find("é"), None);
    }
}
