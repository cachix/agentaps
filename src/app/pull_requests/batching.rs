use super::{Lookup, LookupError, LookupResult, PullRequest, State, is_rate_limit, run_gh};
use gix::{Repository, refs::FullNameRef, remote::Direction};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    fmt::Write,
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

pub(super) const MAX_BATCH_SIZE: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct GitHubRepository {
    owner: String,
    name: String,
}

impl GitHubRepository {
    fn from_url(url: &gix::Url) -> Option<Self> {
        use gix::url::Scheme;
        if url.host() != Some("github.com")
            || !matches!(
                (url.scheme.clone(), url.port),
                (Scheme::Https, None | Some(443)) | (Scheme::Ssh, None | Some(22))
            )
        {
            return None;
        }
        let path = std::str::from_utf8(url.path.as_ref()).ok()?;
        let (owner, name) = path.trim_matches('/').split_once('/')?;
        let name = name.strip_suffix(".git").unwrap_or(name);
        let valid = |value: &str| {
            !value.is_empty()
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
        };
        (valid(owner) && valid(name)).then(|| Self {
            owner: owner.to_ascii_lowercase(),
            name: name.to_ascii_lowercase(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct BranchQuery {
    pub(super) repo: GitHubRepository,
    pub(super) branch: String,
}

impl BranchQuery {
    pub(super) fn from_repo(repo: &Repository, branch: &FullNameRef) -> Option<Self> {
        // Let gh resolve configurations whose base repo or head ref may differ
        // from the only remote's repository and the local branch name.
        let remotes = repo.remote_names();
        if remotes.len() != 1 {
            return None;
        }
        let remote_name = remotes.into_iter().next()?;
        let remote_name = std::str::from_utf8(remote_name.as_ref()).ok()?;
        let branch_name = std::str::from_utf8(branch.shorten().as_ref()).ok()?;
        if repo
            .config_snapshot()
            .string(format!("remote.{remote_name}.gh-resolved").as_str())
            .is_some_and(|resolved| resolved != "base")
            || [Direction::Fetch, Direction::Push]
                .into_iter()
                .any(|direction| {
                    repo.branch_remote_name(branch.shorten(), direction)
                        .is_some_and(|name| name.as_bstr() != remote_name)
                })
            || repo
                .branch_remote_ref_name(branch, Direction::Fetch)
                .transpose()
                .ok()?
                .is_some_and(|name| name.as_ref() != branch)
        {
            return None;
        }
        let remote = repo.find_remote(remote_name).ok()?;
        let repository = GitHubRepository::from_url(remote.url(Direction::Fetch)?)?;
        if !remote.refspecs(Direction::Push).is_empty()
            || remote
                .urls(Direction::Fetch)
                .chain(remote.urls(Direction::Push))
                .any(|url| GitHubRepository::from_url(url).as_ref() != Some(&repository))
        {
            return None;
        }
        Some(Self {
            repo: repository,
            branch: branch_name.into(),
        })
    }

    fn matches_checkout(&self, path: &Path) -> bool {
        let current = gix::discover(path).ok().and_then(|repo| {
            let branch = repo.head_name().ok()??;
            Self::from_repo(&repo, branch.as_ref())
        });
        current.as_ref() == Some(self)
    }
}

fn graphql_request(queries: &[&BranchQuery]) -> Value {
    let mut definitions = Vec::new();
    let mut fields = String::new();
    let mut variables = Map::new();
    for (index, query) in queries.iter().enumerate() {
        for (name, value) in [
            ("owner", &query.repo.owner),
            ("repo", &query.repo.name),
            ("head", &query.branch),
        ] {
            let name = format!("{name}{index}");
            definitions.push(format!("${name}: String!"));
            variables.insert(name, json!(value));
        }
        // Use one page per branch to bound the cost of each batch.
        write!(
            fields,
            r#"
            r{index}: repository(owner: $owner{index}, name: $repo{index}) {{
                isFork
                defaultBranchRef {{ name }}
                pullRequests(headRefName: $head{index}, first: 100,
                             orderBy: {{ field: CREATED_AT, direction: DESC }}) {{
                    nodes {{ number title url state isDraft baseRefName isCrossRepository }}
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepositoryResult {
    is_fork: bool,
    default_branch_ref: Option<NamedRef>,
    pull_requests: PullRequestNodes,
}

#[derive(Deserialize)]
struct NamedRef {
    name: String,
}

#[derive(Deserialize)]
struct PullRequestNodes {
    nodes: Vec<PullRequestNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequestNode {
    #[serde(flatten)]
    request: PullRequest,
    is_cross_repository: bool,
}

impl Response {
    fn into_results(self, queries: &[&BranchQuery]) -> Result<Vec<LookupResult>, LookupError> {
        if self.errors.iter().any(|error| {
            error.kind.as_deref() == Some("RATE_LIMITED") || is_rate_limit(&error.message)
        }) {
            return Err(LookupError::RateLimited);
        }
        let mut data = self.data.ok_or(LookupError::Failed)?;
        Ok(queries
            .iter()
            .enumerate()
            .map(|(index, query)| {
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
                let value = data.remove(&alias).ok_or(LookupError::Failed)?;
                let repo: RepositoryResult =
                    serde_json::from_value(value).map_err(|_| LookupError::Failed)?;
                if repo.is_fork {
                    return Err(LookupError::Fork(query.repo.clone()));
                }
                let is_default = repo
                    .default_branch_ref
                    .is_some_and(|head| head.name == query.branch);
                let mut requests: Vec<_> = repo
                    .pull_requests
                    .nodes
                    .into_iter()
                    .filter(|node| {
                        !node.is_cross_repository
                            && (!is_default || node.request.state == State::Open)
                    })
                    .map(|node| node.request)
                    .collect();
                if requests.iter().any(|request| !request.has_web_url()) {
                    return Err(LookupError::Failed);
                }
                requests.sort_by_key(|request| request.state != State::Open);
                Ok(requests)
            })
            .collect())
    }
}

fn fetch_batch(
    mut command: Command,
    queries: &[&BranchQuery],
    started_at: &mut Option<Instant>,
) -> Result<Vec<LookupResult>, LookupError> {
    use LookupError::Failed;
    if queries.is_empty() {
        return Err(Failed);
    }
    let mut input = tempfile::tempfile().map_err(|_| Failed)?;
    serde_json::to_writer(&mut input, &graphql_request(queries)).map_err(|_| Failed)?;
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
    let output = run_gh(command, started_at)?;
    // gh can report a GraphQL error and still print successful aliases.
    let response: Response =
        serde_json::from_reader(output.stdout.take(4 * 1024 * 1024)).map_err(|_| Failed)?;
    response.into_results(queries)
}

pub(super) fn lookup_batch(command: Command, batch: Vec<(PathBuf, BranchQuery)>) -> Vec<Lookup> {
    let mut queries = Vec::new();
    let mut indices = HashMap::new();
    let aliases: Vec<_> = batch
        .iter()
        .map(|(path, query)| {
            query.matches_checkout(path).then(|| {
                *indices.entry(query).or_insert_with(|| {
                    queries.push(query);
                    queries.len() - 1
                })
            })
        })
        .collect();
    let mut started_at = None;
    let response = fetch_batch(command, &queries, &mut started_at);
    batch
        .into_iter()
        .zip(aliases)
        .map(|((path, query), alias)| {
            let result = match (&response, alias) {
                (Err(error), _) => Err(error.clone()),
                (Ok(results), Some(index)) if query.matches_checkout(&path) => {
                    results[index].clone()
                }
                _ => Err(LookupError::Failed),
            };
            Lookup {
                path,
                branch: query.branch,
                started_at,
                result,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::{ProjectView, PullRequests};
    use super::*;

    fn query(name: &str, branch: &str) -> BranchQuery {
        BranchQuery {
            repo: GitHubRepository {
                owner: "example".into(),
                name: name.into(),
            },
            branch: branch.into(),
        }
    }

    fn node(number: u64, state: &str, cross_repository: bool) -> Value {
        json!({
            "number": number,
            "title": "Test pull request",
            "url": format!("https://github.com/example/project/pull/{number}"),
            "state": state,
            "isDraft": false,
            "baseRefName": "main",
            "isCrossRepository": cross_repository,
        })
    }

    fn repository(is_fork: bool, nodes: Vec<Value>) -> Value {
        json!({"isFork": is_fork, "defaultBranchRef": {"name": "main"}, "pullRequests": {"nodes": nodes}})
    }

    #[test]
    fn scheduler_bounds_batches_and_requeues_discovered_forks() {
        let projects: Vec<_> = (0..10)
            .map(|index| ProjectView {
                path: format!("checkout-{index}").into(),
                branch: "feature".into(),
                ssh_host: None,
                sync_counts: None,
                agents: Vec::new(),
            })
            .collect();
        let mut requests = PullRequests::default();
        for project in &projects {
            requests.batch_queries.insert(
                project.path.clone(),
                query(project.path.to_str().unwrap(), "feature"),
            );
        }
        let requested = &projects[9];
        requests.request_refresh(requested);
        let now = Instant::now();
        let first = requests.next_project(&projects, Some(8), now).unwrap();
        let batch = requests.batch_projects(first, &projects, Some(8), now);
        assert_eq!(batch.len(), MAX_BATCH_SIZE);
        assert_eq!(batch[0].0, requested.path);
        assert_eq!(batch[1].0, projects[8].path);

        requests.refresh_requested.clear();
        let repo = batch[0].1.repo.clone();
        assert!(!requests.apply(
            Lookup {
                path: requested.path.clone(),
                branch: requested.branch.clone(),
                started_at: None,
                result: Err(LookupError::Fork(repo)),
            },
            &projects,
            now,
        ));
        let first = requests.next_project(&projects, Some(8), now).unwrap();
        assert_eq!(first.path, requested.path);
        assert!(
            requests
                .batch_projects(first, &projects, Some(8), now)
                .is_empty()
        );
    }

    #[test]
    fn keeps_matching_pull_requests_with_open_first() {
        let response: Response = serde_json::from_value(json!({
            "data": {
                "r0": repository(false, vec![node(4, "OPEN", true), node(3, "MERGED", false), node(2, "OPEN", false), node(1, "OPEN", false)]),
                "r1": repository(false, vec![node(3, "MERGED", false)]),
                "r2": null,
                "r3": repository(true, vec![]),
            },
            "errors": [{"message": "Repository not found", "path": ["r2"]}],
        })).unwrap();
        let fork = query("fork", "feature");
        let results = response
            .into_results(&[
                &query("one", "feature"),
                &query("two", "main"),
                &query("three", "feature"),
                &fork,
            ])
            .unwrap();
        let numbers: Vec<_> = results[0]
            .as_ref()
            .unwrap()
            .iter()
            .map(|pr| pr.number)
            .collect();
        assert_eq!(numbers, [2, 1, 3]);
        assert_eq!(results[1], Ok(vec![]));
        assert_eq!(results[2], Err(LookupError::Failed));
        assert_eq!(results[3], Err(LookupError::Fork(fork.repo)));
    }

    #[cfg(unix)]
    #[test]
    fn sends_unique_branches_in_one_cli_call_and_keeps_partial_data() {
        let folder = tempfile::tempdir().unwrap();
        let checkout = |directory: &str, remote: &str| {
            let path = folder.path().join(directory);
            let repo = gix::init(&path).unwrap();
            std::fs::write(
                repo.git_dir().join("HEAD"),
                "ref: refs/heads/feature/batched\n",
            )
            .unwrap();
            let mut config = std::fs::OpenOptions::new()
                .append(true)
                .open(repo.git_dir().join("config"))
                .unwrap();
            use std::io::Write as _;
            writeln!(config, "[remote \"origin\"]\n\turl = {remote}\n[branch \"feature/batched\"]\n\tremote = origin\n\tmerge = refs/heads/feature/batched").unwrap();
            path
        };
        let one = checkout("one", "https://github.com/example/one.git");
        let duplicate = checkout("duplicate", "git@github.com:example/one.git");
        let two = checkout("two", "https://github.com/example/two.git");
        let query_for = |path: &Path| {
            let repo = gix::discover(path).unwrap();
            BranchQuery::from_repo(&repo, repo.head_name().unwrap().unwrap().as_ref()).unwrap()
        };
        assert_eq!(query_for(&one), query_for(&duplicate));
        let input = folder.path().join("input.json");
        let output = json!({
            "data": {"r0": repository(false, vec![node(42, "OPEN", false)]), "r1": null},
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
        let batch = [one, duplicate, two]
            .into_iter()
            .map(|path| {
                let query = query_for(&path);
                (path, query)
            })
            .collect();
        let results = lookup_batch(command, batch);
        let input: Value = serde_json::from_slice(&std::fs::read(input).unwrap()).unwrap();
        assert_eq!(input["variables"]["head0"], "feature/batched");
        assert_eq!(input["variables"]["repo0"], "one");
        assert_eq!(input["variables"]["repo1"], "two");
        assert!(input["variables"].get("repo2").is_none());
        assert_eq!(results[0].result.as_ref().unwrap()[0].number, 42);
        assert_eq!(results[0].result, results[1].result);
        assert_eq!(results[2].result, Err(LookupError::Failed));
        assert!(results[0].started_at.is_some());
        assert!(
            results
                .iter()
                .all(|result| result.started_at == results[0].started_at)
        );
    }
}
