use crate::config::{ChatEntry, Role};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::LazyLock};

/// A session stores only the GitHub identity. Titles and statuses are shared in memory.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct PullRequestRef {
    pub owner: String,
    pub repo: String,
    pub number: i32,
}

impl PullRequestRef {
    pub(crate) fn label(&self) -> String {
        format!("{}/{} #{}", self.owner, self.repo, self.number)
    }

    pub(crate) fn url(&self) -> String {
        format!(
            "https://github.com/{}/{}/pull/{}",
            self.owner, self.repo, self.number
        )
    }
}

pub(super) fn reported_pull_requests(messages: &[ChatEntry]) -> Vec<PullRequestRef> {
    static LINKS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i-u)\bhttps://github\.com/([a-z0-9-]+)/([a-z0-9_.-]+)/pull/([0-9]+)")
            .expect("valid GitHub pull request pattern")
    });
    let mut seen = HashSet::new();
    let mut requests = Vec::new();
    for message in messages
        .iter()
        .filter(|message| message.role == Role::Agent)
    {
        for captures in LINKS.captures_iter(&message.text) {
            let suffix = &message.text[captures.get(0).expect("whole match").end()..];
            if suffix.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '%')) {
                continue;
            }
            let Ok(number @ 1..) = captures[3].parse::<i32>() else {
                continue;
            };
            let request = PullRequestRef {
                owner: captures[1].to_ascii_lowercase(),
                repo: captures[2].to_ascii_lowercase(),
                number,
            };
            if seen.insert(request.clone()) {
                requests.push(request);
            }
        }
    }
    requests
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_pull_requests_use_unique_github_links_from_agent_replies() {
        let entry = |role, text: &str| ChatEntry {
            role,
            key: None,
            text: text.into(),
            images: Vec::new(),
        };
        let requests = reported_pull_requests(&[
            entry(Role::User, "https://github.com/owner/project/pull/1"),
            entry(Role::Tool, "https://github.com/owner/project/pull/2"),
            entry(
                Role::Agent,
                concat!(
                    "[Update](https://github.com/Owner/project/pull/42/files) and ",
                    "<https://github.com/owner/other/pull/42?from=chat>.",
                ),
            ),
            entry(
                Role::Agent,
                concat!(
                    "https://github.com/owner/PROJECT/pull/42#summary\n",
                    "https://github.com/owner/project/pull/43wrong\n",
                    "https://github.com.evil/owner/project/pull/44\n",
                    "https://github.com/owner/project/pull/45.",
                ),
            ),
        ]);
        assert_eq!(
            requests
                .iter()
                .map(PullRequestRef::label)
                .collect::<Vec<_>>(),
            ["owner/project #42", "owner/other #42", "owner/project #45"]
        );
        assert_eq!(
            requests[0].url(),
            "https://github.com/owner/project/pull/42"
        );
        assert_eq!(requests[1].url(), "https://github.com/owner/other/pull/42");
    }
}
