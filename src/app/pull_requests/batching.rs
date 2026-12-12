use super::{Batch, LookupError, LookupResult, PullRequestRef, is_rate_limit, run_gh};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    fmt::Write,
    io::{Read, Seek},
    process::Command,
};

pub(super) const MAX_BATCH_SIZE: usize = 8;

fn graphql_request(requests: &[PullRequestRef]) -> Value {
    let mut definitions = Vec::new();
    let mut fields = String::new();
    let mut variables = Map::new();
    for (index, request) in requests.iter().enumerate() {
        definitions.push(format!(
            "$owner{index}: String!, $repo{index}: String!, $number{index}: Int!"
        ));
        variables.insert(format!("owner{index}"), json!(request.owner));
        variables.insert(format!("repo{index}"), json!(request.repo));
        variables.insert(format!("number{index}"), json!(request.number));
        write!(
            fields,
            r#"
            r{index}: repository(owner: $owner{index}, name: $repo{index}) {{
                pullRequest(number: $number{index}) {{
                    title state isDraft baseRefName headRefName
                }}
            }}"#
        )
        .unwrap();
    }
    json!({
        "query": format!("query ({}) {{{fields} }}", definitions.join(", ")),
        "variables": variables,
    })
}

#[derive(Deserialize)]
struct Response {
    data: Option<Map<String, Value>>,
    #[serde(default)]
    errors: Vec<GraphqlError>,
}

#[derive(Deserialize)]
struct GraphqlError {
    message: String,
    path: Option<Vec<Value>>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

impl Response {
    fn into_results(self, count: usize) -> Result<Vec<LookupResult>, LookupError> {
        if self.errors.iter().any(|error| {
            error.kind.as_deref() == Some("RATE_LIMITED") || is_rate_limit(&error.message)
        }) {
            return Err(LookupError::RateLimited);
        }
        let mut data = self.data.ok_or(LookupError::Failed)?;
        Ok((0..count)
            .map(|index| {
                let alias = format!("r{index}");
                if self.errors.iter().any(|error| {
                    error
                        .path
                        .as_ref()
                        .and_then(|path| path.first())
                        .is_none_or(|root| root == &alias)
                }) {
                    return Err(LookupError::Failed);
                }
                let mut repo = data.remove(&alias).ok_or(LookupError::Failed)?;
                let request = repo.get_mut("pullRequest").ok_or(LookupError::Failed)?;
                serde_json::from_value(request.take()).map_err(|_| LookupError::Failed)
            })
            .collect())
    }
}

fn fetch_batch(
    mut command: Command,
    requests: &[PullRequestRef],
) -> Result<Vec<LookupResult>, LookupError> {
    use LookupError::Failed;
    let mut input = tempfile::tempfile().map_err(|_| Failed)?;
    serde_json::to_writer(&mut input, &graphql_request(requests)).map_err(|_| Failed)?;
    input.rewind().map_err(|_| Failed)?;
    command
        .args([
            "api",
            "graphql",
            "--hostname",
            "github.com",
            "--method",
            "POST",
            "--input",
            "-",
        ])
        .stdin(input);
    let output = run_gh(command)?;
    // gh can report a GraphQL error and still print successful aliases.
    let response: Response =
        serde_json::from_reader(output.take(1024 * 1024)).map_err(|_| Failed)?;
    response.into_results(requests.len())
}

pub(super) fn lookup_batch(command: Command, requests: Vec<PullRequestRef>) -> Batch {
    let results =
        fetch_batch(command, &requests).unwrap_or_else(|error| vec![Err(error); requests.len()]);
    requests.into_iter().zip(results).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::app::pull_requests::State;

    #[test]
    fn graphql_rate_limits_pause_the_batch() {
        let response: Response = serde_json::from_value(json!({
            "errors": [{"message": "Try again later", "type": "RATE_LIMITED"}]
        }))
        .unwrap();
        assert_eq!(response.into_results(2), Err(LookupError::RateLimited));
    }

    #[cfg(unix)]
    #[test]
    fn queries_exact_repositories_and_numbers_in_one_call_and_keeps_partial_data() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("input.json");
        let output = json!({
            "data": {
                "r0": {"pullRequest": {
                    "title": "First PR", "state": "OPEN", "isDraft": false,
                    "headRefName": "feature", "baseRefName": "main"
                }},
                "r1": null
            },
            "errors": [{"message": "Repository not found", "path": ["r1"]}],
        });
        let mut command = Command::new("sh");
        command
            .args([
                "-c",
                r#"
            output=$1
            input=$2
            shift 2
            test "$*" = 'api graphql --hostname github.com --method POST --input -' || exit 2
            cat > "$input"
            printf '%s' "$output"
            exit 1
        "#,
                "gh",
                &output.to_string(),
            ])
            .arg(&input);
        let requests = ["one", "two"].map(|repo| PullRequestRef {
            owner: "example".into(),
            repo: repo.into(),
            number: 42,
        });
        let results = lookup_batch(command, requests.to_vec());
        let input: Value = serde_json::from_slice(&std::fs::read(input).unwrap()).unwrap();
        assert_eq!(input["variables"]["repo0"], "one");
        assert_eq!(input["variables"]["repo1"], "two");
        assert_eq!(input["variables"]["number0"], 42);
        assert_eq!(input["variables"]["number1"], 42);
        assert_eq!(results[0].0, requests[0]);
        assert_eq!(results[0].1.as_ref().unwrap().state, State::Open);
        assert_eq!(results[1], (requests[1].clone(), Err(LookupError::Failed)));
    }

    #[cfg(unix)]
    #[test]
    fn detects_cli_rate_limits_and_connection_failures() {
        for (message, error) in [
            (
                "GraphQL: API rate limit exceeded for user",
                LookupError::RateLimited,
            ),
            (
                "HTTP 403: You have exceeded a secondary rate limit.",
                LookupError::RateLimited,
            ),
            (
                "HTTP 429 (https://api.github.com/graphql)",
                LookupError::RateLimited,
            ),
            ("error connecting to api.github.com", LookupError::Failed),
        ] {
            let mut command = Command::new("sh");
            command.args(["-c", r#"echo "$1" >&2; exit 1"#, "gh", message]);
            let request = PullRequestRef {
                owner: "owner".into(),
                repo: "project".into(),
                number: 42,
            };
            assert_eq!(fetch_batch(command, &[request]).unwrap_err(), error);
        }
    }
}
