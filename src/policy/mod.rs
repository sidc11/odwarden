//! Decides what the findings mean for the commit.

pub mod exceptions;
pub mod identity;

use crate::config::Policy;
use crate::finding::Finding;

pub fn blocks(policy: &Policy, findings: &[Finding]) -> bool {
    findings
        .iter()
        .any(|finding| policy.block_on.contains(&finding.severity))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn only_the_configured_severities_block() {
        let findings = [Finding::fact("r", Path::new("a"), 1, String::new(), "")];
        assert!(blocks(&Policy::default(), &findings));
        assert!(!blocks(&Policy::default(), &[]));
        assert!(!blocks(
            &Policy {
                block_on: vec![],
                ..Policy::default()
            },
            &findings
        ));
    }
}
