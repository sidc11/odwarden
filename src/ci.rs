//! What the CI service says about the current run.

use std::io::Write;

use serde_json::Value;

/// Whether this run is for code from a fork, written by somebody who cannot
/// write to the repository. Such a run must not spend the money of the owner.
/// The services do not give it secrets either, unless they are set up wrongly.
pub fn is_from_fork() -> bool {
    let variable = |name: &str| std::env::var(name).unwrap_or_default();
    let event = if variable("GITHUB_ACTIONS") == "true" {
        let file = std::fs::read_to_string(variable("GITHUB_EVENT_PATH"));
        serde_json::from_str(&file.unwrap_or_default()).unwrap_or_default()
    } else {
        Value::Null
    };
    github(&variable("GITHUB_EVENT_NAME"), &event)
        || gitlab(
            &variable("CI_MERGE_REQUEST_SOURCE_PROJECT_ID"),
            &variable("CI_MERGE_REQUEST_PROJECT_ID"),
        )
}

fn github(name: &str, event: &Value) -> bool {
    // These two get secrets also for a fork.
    if matches!(name, "pull_request_target" | "workflow_run") {
        return true;
    }
    let request = &event["pull_request"];
    // The fork can be deleted; then its name is missing.
    !request.is_null()
        && request["head"]["repo"]["full_name"] != request["base"]["repo"]["full_name"]
}

fn gitlab(source: &str, target: &str) -> bool {
    !source.is_empty() && source != target
}

/// Shows the report on the page of the GitHub run. Without that, it is still in
/// the log, so an error does not matter.
pub fn add_summary(markdown: &str) {
    let Some(file) = std::env::var_os("GITHUB_STEP_SUMMARY") else {
        return;
    };
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
    {
        let _ = file.write_all(markdown.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn forks_are_recognized() {
        let event = |head: Value| json!({"pull_request": {"head": {"repo": head}, "base": {"repo": {"full_name": "a/b"}}}});
        assert!(!github("pull_request", &event(json!({"full_name": "a/b"}))));
        assert!(github("pull_request", &event(json!({"full_name": "x/b"}))));
        assert!(github("pull_request", &event(Value::Null)));
        assert!(github("pull_request_target", &Value::Null));
        assert!(!github("push", &json!({"ref": "refs/heads/main"})));
        assert!(!github("", &Value::Null));
        assert!(gitlab("7", "3") && !gitlab("3", "3") && !gitlab("", ""));
    }
}
