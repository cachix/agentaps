use super::ProjectView;
use crate::config::{ChatEntry, Role};
use gix::{ObjectId, Repository, refs::FullName, refs::FullNameRef, remote::Direction};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    fs::File,
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::{
        LazyLock,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

mod batching;
use batching::{BranchQuery, GitHubRepository};

const REFRESH_INTERVAL: Duration = Duration::from_mins(10);
const MERGED_REFRESH_INTERVAL: Duration = Duration::from_hours(1);
const MIN_RETRY_DELAY: Duration = Duration::from_mins(2);
const MAX_RETRY_DELAY: Duration = Duration::from_hours(1);
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);
const LOOKUP_SPACING: Duration = Duration::from_secs(30);
const RATE_LIMIT_COOLDOWN: Duration = Duration::from_hours(1);

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct PullRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: State,
    pub is_draft: bool,
    pub base_ref_name: String,
}

impl PullRequest {
    pub(super) fn status_label(&self) -> &'static str {
        match self.state {
            State::Open if self.is_draft => "Draft",
            State::Open => "Open",
            State::Closed => "Closed",
            State::Merged => "Merged",
        }
    }

    fn has_web_url(&self) -> bool {
        url::Url::parse(&self.url).is_ok_and(|url| url.scheme() == "https" && url.has_host())
    }
}

pub(super) struct ReportedPullRequest {
    pub label: String,
    pub url: String,
}

pub(super) fn reported_pull_requests(messages: &[ChatEntry]) -> Vec<ReportedPullRequest> {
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
            let matched = captures.get(0).expect("whole match");
            let suffix = &message.text[matched.end()..];
            if suffix.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '%')) {
                continue;
            }
            let Ok(number @ 1..) = captures[3].parse::<u64>() else {
                continue;
            };
            let repo = format!("{}/{}", &captures[1], &captures[2]);
            if seen.insert((repo.to_ascii_lowercase(), number)) {
                requests.push(ReportedPullRequest {
                    label: format!("{repo} #{number}"),
                    url: format!("https://github.com/{repo}/pull/{number}"),
                });
            }
        }
    }
    requests
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub(super) enum State {
    Open,
    Closed,
    Merged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum LookupError {
    Failed,
    RateLimited,
    Fork(GitHubRepository),
}

type LookupResult = Result<Vec<PullRequest>, LookupError>;

struct Lookup {
    path: PathBuf,
    branch: String,
    started_at: Option<Instant>,
    result: LookupResult,
}

#[derive(PartialEq, Eq)]
struct TrackingTip {
    name: FullName,
    commit: ObjectId,
}

type TrackingTips = [Option<TrackingTip>; 2];

#[derive(Default)]
struct BranchLookup {
    requests: Vec<PullRequest>,
    next_check: Option<Instant>,
    retry_delay: Option<Duration>,
}

impl BranchLookup {
    fn refresh_interval(&self) -> Duration {
        if !self.requests.is_empty() && self.requests.iter().all(|pr| pr.state == State::Merged) {
            MERGED_REFRESH_INTERVAL
        } else {
            REFRESH_INTERVAL
        }
    }

    fn update(&mut self, result: LookupResult, now: Instant) -> bool {
        match result {
            Ok(requests) => {
                let changed = self.requests != requests
                    || (!requests.is_empty() && self.retry_delay.is_some());
                self.requests = requests;
                self.next_check = Some(now + self.refresh_interval());
                self.retry_delay = None;
                changed
            }
            Err(_) => {
                let changed = !self.requests.is_empty() && self.retry_delay.is_none();
                let delay = match self.retry_delay {
                    Some(delay) => (delay * 2).min(MAX_RETRY_DELAY),
                    None if self.next_check.is_some() => self.refresh_interval(),
                    None => MIN_RETRY_DELAY,
                };
                self.next_check = Some(now + delay);
                self.retry_delay = Some(delay);
                changed
            }
        }
    }
}

#[derive(Default)]
pub(super) struct PullRequests {
    lookups: HashMap<PathBuf, HashMap<String, BranchLookup>>,
    tracking_tips: HashMap<PathBuf, HashMap<String, TrackingTips>>,
    batch_queries: HashMap<PathBuf, BranchQuery>,
    forks: HashSet<GitHubRepository>,
    refresh_requested: HashSet<PathBuf>,
    pending: Option<Receiver<Vec<Lookup>>>,
    next_lookup: Option<Instant>,
}

impl PullRequests {
    fn cached(&self, project: &ProjectView) -> Option<&BranchLookup> {
        self.lookups.get(&project.path)?.get(&project.branch)
    }

    pub(super) fn for_project(&self, project: &ProjectView) -> Option<(&[PullRequest], bool)> {
        if project.ssh_host.is_some() {
            return None;
        }
        let cached = self.cached(project)?;
        (!cached.requests.is_empty())
            .then_some((cached.requests.as_slice(), cached.retry_delay.is_some()))
    }

    pub(super) fn request_refresh(&mut self, project: &ProjectView) {
        if project.ssh_host.is_none() {
            self.refresh_requested.insert(project.path.clone());
        }
    }

    pub(super) fn observe_branch(&mut self, path: &Path, repo: &Repository, branch: &FullNameRef) {
        if let Some(query) = BranchQuery::from_repo(repo, branch) {
            self.batch_queries.insert(path.to_owned(), query);
        } else {
            self.batch_queries.remove(path);
        }
        let Ok(tips) = tracking_tips(repo, branch) else {
            return;
        };
        match self
            .tracking_tips
            .entry(path.to_owned())
            .or_default()
            .entry(branch.shorten().to_string())
        {
            Entry::Vacant(entry) => {
                entry.insert(tips);
            }
            Entry::Occupied(mut entry) => {
                if entry.get() != &tips {
                    entry.insert(tips);
                    self.refresh_requested.insert(path.to_owned());
                }
            }
        }
    }

    fn due_projects<'a>(
        &self,
        projects: &'a [ProjectView],
        active: Option<usize>,
        now: Instant,
    ) -> impl Iterator<Item = (u8, &'a ProjectView)> {
        projects
            .iter()
            .enumerate()
            .filter(|(_, project)| project.ssh_host.is_none())
            .filter_map(move |(index, project)| {
                if self.refresh_requested.contains(&project.path) {
                    return Some((0, project));
                }
                let active = active == Some(index);
                let due = self.cached(project).is_none_or(|cached| {
                    active && cached.next_check.is_some_and(|deadline| now >= deadline)
                });
                due.then_some((if active { 1 } else { 2 }, project))
            })
    }

    fn next_project<'a>(
        &self,
        projects: &'a [ProjectView],
        active: Option<usize>,
        now: Instant,
    ) -> Option<&'a ProjectView> {
        if self.pending.is_some() || self.next_lookup.is_some_and(|deadline| now < deadline) {
            return None;
        }
        self.due_projects(projects, active, now)
            .min_by_key(|(priority, _)| *priority)
            .map(|(_, project)| project)
    }

    fn batch_query(&self, project: &ProjectView) -> Option<&BranchQuery> {
        self.batch_queries
            .get(&project.path)
            .filter(|query| query.branch == project.branch && !self.forks.contains(&query.repo))
    }

    fn batch_projects(
        &self,
        first: &ProjectView,
        projects: &[ProjectView],
        active: Option<usize>,
        now: Instant,
    ) -> Vec<(PathBuf, BranchQuery)> {
        if self.batch_query(first).is_none() {
            return Vec::new();
        }
        let mut due: Vec<_> = self
            .due_projects(projects, active, now)
            .filter_map(|(priority, project)| {
                Some((priority, &project.path, self.batch_query(project)?))
            })
            .collect();
        due.sort_by_key(|(priority, _, _)| *priority);
        due.into_iter()
            .take(batching::MAX_BATCH_SIZE)
            .map(|(_, path, query)| (path.clone(), query.clone()))
            .collect()
    }

    pub(super) fn schedule(&mut self, projects: &[ProjectView], active: Option<usize>) {
        let now = Instant::now();
        let Some(project) = self.next_project(projects, active, now) else {
            return;
        };
        let path = project.path.clone();
        let branch = project.branch.clone();
        let batch = self.batch_projects(project, projects, active, now);
        let use_batch = !batch.is_empty();
        if use_batch {
            for (path, _) in &batch {
                self.refresh_requested.remove(path);
            }
        } else {
            self.refresh_requested.remove(&path);
        }

        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        thread::spawn(move || {
            let results = if use_batch {
                batching::lookup_batch(Command::new("gh"), batch)
            } else {
                let mut started_at = None;
                let result = lookup(Command::new("gh"), &path, &branch, &mut started_at);
                vec![Lookup {
                    path,
                    branch,
                    started_at,
                    result,
                }]
            };
            let _ = tx.send(results);
        });
    }

    fn apply(&mut self, lookup: Lookup, projects: &[ProjectView], now: Instant) -> bool {
        let rate_limited = matches!(lookup.result, Err(LookupError::RateLimited));
        if rate_limited {
            // gh does not expose the HTTP reset or retry headers in this command.
            self.next_lookup = Some(now + RATE_LIMIT_COOLDOWN);
        } else if let Some(started_at) = lookup.started_at {
            self.next_lookup = self.next_lookup.max(Some(started_at + LOOKUP_SPACING));
        }
        let matches_checkout = projects.iter().any(|project| {
            project.ssh_host.is_none()
                && project.path == lookup.path
                && project.branch == lookup.branch
        });
        if let Err(LookupError::Fork(repo)) = lookup.result {
            self.forks.insert(repo);
            if matches_checkout {
                self.refresh_requested.insert(lookup.path);
            }
            return false;
        }
        if !matches_checkout {
            return false;
        }
        if rate_limited {
            self.refresh_requested.insert(lookup.path.clone());
        }
        self.lookups
            .entry(lookup.path)
            .or_default()
            .entry(lookup.branch)
            .or_default()
            .update(lookup.result, now)
    }

    pub(super) fn poll(&mut self, projects: &[ProjectView], active: Option<usize>) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        let changed = match rx.try_recv() {
            Ok(lookups) => {
                let now = Instant::now();
                let mut changed = false;
                for lookup in lookups {
                    changed |= self.apply(lookup, projects, now);
                }
                changed
            }
            Err(TryRecvError::Disconnected) => false,
            Err(TryRecvError::Empty) => return false,
        };
        self.pending = None;
        self.schedule(projects, active);
        changed
    }
}

fn tracking_tips(repo: &Repository, branch: &FullNameRef) -> gix::Result<TrackingTips> {
    let push = repo
        .branch_remote_tracking_ref_name(branch, Direction::Push)
        .transpose()?
        .or_else(|| same_branch_tracking_ref(repo, branch));
    let upstream = repo
        .branch_remote_tracking_ref_name(branch, Direction::Fetch)
        .transpose()?;
    let read = |name: Option<FullName>| -> gix::Result<_> {
        let Some(name) = name else {
            return Ok(None);
        };
        let commit = repo
            .try_find_reference(name.as_ref())?
            .and_then(|reference| reference.try_id().map(|id| id.detach()));
        Ok(commit.map(|commit| TrackingTip { name, commit }))
    };
    // Both names commonly resolve to the same ref.
    let upstream = upstream.filter(|name| Some(name) != push.as_ref());
    Ok([read(push)?, read(upstream)?])
}

fn same_branch_tracking_ref(repo: &Repository, branch: &FullNameRef) -> Option<FullName> {
    // An explicit `git push origin HEAD` can update a tracking ref before the
    // branch has an upstream. Map its name through the push remote's fetch specs.
    let remote = match repo.branch_remote(branch.shorten(), Direction::Push) {
        Some(remote) => remote.ok()?,
        None => repo
            .find_remote(repo.remote_default_name(Direction::Push)?)
            .ok()?,
    };
    let specs = remote.refspecs(Direction::Fetch);
    let group = gix::refspec::MatchGroup::from_fetch_specs(specs.iter().map(|spec| spec.to_ref()));
    let id = repo.object_hash().null();
    let result = group.match_lhs(std::iter::once(gix::refspec::match_group::Item {
        full_ref_name: branch.as_bstr(),
        target: &id,
        object: None,
    }));
    let name = result
        .mappings
        .into_iter()
        .find_map(|mapping| mapping.rhs)?;
    FullName::try_from(name.into_owned()).ok()
}

struct GhOutput {
    status: ExitStatus,
    stdout: File,
    message: String,
}

fn is_rate_limit(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("http 429")
        || (lower.contains("rate limit") && (lower.contains("exceed") || lower.contains("reached")))
}

fn lookup(
    mut command: Command,
    path: &Path,
    branch: &str,
    started_at: &mut Option<Instant>,
) -> LookupResult {
    use LookupError::Failed;
    // Let gh resolve the PR from the current branch's Git config, including fork
    // remotes and refs created by gh pr checkout. Check HEAD on both sides of the lookup.
    let matching_checkout = || {
        let repo = gix::discover(path).map_err(|_| Failed)?;
        let name = repo.head_name().map_err(|_| Failed)?.ok_or(Failed)?;
        (name.shorten() == branch).then_some(repo).ok_or(Failed)
    };
    if matching_checkout()?.remote_names().is_empty() {
        return Ok(Vec::new());
    }

    command
        .args([
            "pr",
            "view",
            "--json",
            "number,title,url,state,isDraft,baseRefName",
        ])
        .current_dir(path)
        .stdin(Stdio::null());
    let output = run_gh(command, started_at)?;
    matching_checkout()?;
    if !output.status.success() {
        // gh uses the same exit code for a missing PR and other failures.
        return if output.status.code() == Some(1)
            && output
                .message
                .trim_end()
                .lines()
                .last()
                .is_some_and(|line| line.starts_with("no pull requests found for branch "))
        {
            Ok(Vec::new())
        } else {
            Err(Failed)
        };
    }
    let request: PullRequest =
        serde_json::from_reader(output.stdout.take(32 * 1024)).map_err(|_| Failed)?;
    request.has_web_url().then_some(vec![request]).ok_or(Failed)
}

fn run_gh(mut command: Command, started_at: &mut Option<Instant>) -> Result<GhOutput, LookupError> {
    use LookupError::{Failed, RateLimited};

    let mut output = tempfile::tempfile().map_err(|_| Failed)?;
    let mut stderr = tempfile::tempfile().map_err(|_| Failed)?;
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .env_remove("GH_REPO")
        .env_remove("GH_DEBUG")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdout(output.try_clone().map_err(|_| Failed)?)
        .stderr(stderr.try_clone().map_err(|_| Failed)?)
        .spawn()
        .map_err(|_| Failed)?;
    let started = Instant::now();
    *started_at = Some(started);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < LOOKUP_TIMEOUT => {
                thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failed);
            }
        }
    };
    let mut message = String::new();
    if !status.success() {
        stderr.rewind().map_err(|_| Failed)?;
        stderr
            .take(8192)
            .read_to_string(&mut message)
            .map_err(|_| Failed)?;
        if is_rate_limit(&message) {
            return Err(RateLimited);
        }
    }
    output.rewind().map_err(|_| Failed)?;
    Ok(GhOutput {
        status,
        stdout: output,
        message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(path: &str, branch: &str) -> ProjectView {
        ProjectView {
            path: path.into(),
            ssh_host: None,
            branch: branch.into(),
            sync_counts: None,
            agents: Vec::new(),
        }
    }

    fn request(state: State) -> PullRequest {
        PullRequest {
            number: 42,
            title: "Update project".into(),
            url: "https://github.com/owner/project/pull/42".into(),
            state,
            is_draft: false,
            base_ref_name: "main".into(),
        }
    }

    fn record(
        requests: &mut PullRequests,
        projects: &[ProjectView],
        index: usize,
        result: LookupResult,
        now: Instant,
    ) -> bool {
        requests.apply(
            Lookup {
                path: projects[index].path.clone(),
                branch: projects[index].branch.clone(),
                started_at: None,
                result,
            },
            projects,
            now,
        )
    }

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
                .map(|pr| pr.label.as_str())
                .collect::<Vec<_>>(),
            ["Owner/project #42", "owner/other #42", "owner/project #45"]
        );
        assert_eq!(requests[0].url, "https://github.com/Owner/project/pull/42");
        assert_eq!(requests[1].url, "https://github.com/owner/other/pull/42");
    }

    #[test]
    fn terminal_pushes_refresh_cached_prs_via_tracking_refs() {
        let directory = tempfile::tempdir().unwrap();
        let remote = directory.path().join("remote.git");
        let checkout = directory.path().join("checkout");
        let git = |path: &Path, args: &[&str]| {
            let output = Command::new("git")
                .current_dir(path)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        std::fs::create_dir(&remote).unwrap();
        std::fs::create_dir(&checkout).unwrap();
        git(&remote, &["init", "-q", "--bare"]);
        git(&checkout, &["init", "-qb", "feature"]);
        git(
            &checkout,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(
            &checkout,
            &[
                "config",
                "remote.origin.fetch",
                "+refs/heads/*:refs/remotes/published/*",
            ],
        );
        let commit = || {
            git(
                &checkout,
                &[
                    "-c",
                    "user.name=Agentaps",
                    "-c",
                    "user.email=agentaps@example.invalid",
                    "commit",
                    "--allow-empty",
                    "-qm",
                    "Test push",
                ],
            )
        };
        let observe = |requests: &mut PullRequests| {
            let repo = gix::discover(&checkout).unwrap();
            let branch = repo.head_name().unwrap().unwrap();
            requests.observe_branch(&checkout, &repo, branch.as_ref());
        };

        let projects = [project(checkout.to_str().unwrap(), "feature")];
        let mut requests = PullRequests::default();
        let now = Instant::now();
        record(&mut requests, &projects, 0, Ok(vec![]), now);
        observe(&mut requests);

        commit();
        git(
            &checkout,
            &["push", "-q", "origin", "HEAD:refs/heads/unrelated"],
        );
        observe(&mut requests);
        assert!(requests.next_project(&projects, None, now).is_none());

        git(&checkout, &["push", "-q", "origin", "HEAD"]);
        observe(&mut requests);
        assert!(requests.next_project(&projects, None, now).is_some());
        assert!(requests.refresh_requested.remove(&checkout));
        observe(&mut requests);
        assert!(requests.next_project(&projects, None, now).is_none());

        commit();
        observe(&mut requests);
        assert!(requests.next_project(&projects, None, now).is_none());
        git(
            &checkout,
            &["push", "-qu", "origin", "HEAD:refs/heads/renamed"],
        );
        observe(&mut requests);
        assert!(requests.next_project(&projects, None, now).is_some());
    }

    #[cfg(unix)]
    #[test]
    fn distinguishes_missing_pull_requests_and_rate_limits_from_other_failures() {
        let directory = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .current_dir(directory.path())
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        git(&["init", "-qb", "feature"]);
        git(&[
            "remote",
            "add",
            "origin",
            "https://github.com/owner/project.git",
        ]);
        let gh = |script: &str| {
            let mut command = Command::new("sh");
            command.args(["-c", script, "gh"]);
            command
        };
        let success = r#"test "$*" = 'pr view --json number,title,url,state,isDraft,baseRefName' &&
            printf '%s' '{"number":42,"title":"Test PR","url":"https://github.com/owner/project/pull/42","state":"OPEN","isDraft":true,"baseRefName":"main"}'"#;
        let run = |script| {
            let mut started_at = None;
            let result = lookup(gh(script), directory.path(), "feature", &mut started_at);
            assert!(started_at.is_some());
            result
        };
        let request = run(success).unwrap().pop().unwrap();
        assert_eq!(request.number, 42);
        assert_eq!(request.title, "Test PR");
        assert_eq!(request.state, State::Open);
        assert!(request.is_draft);
        let mut started_at = None;
        assert_eq!(
            lookup(
                gh(success),
                directory.path(),
                "other-branch",
                &mut started_at
            ),
            Err(LookupError::Failed)
        );
        assert!(started_at.is_none());
        assert_eq!(
            run(r#"echo 'no pull requests found for branch "feature"' >&2; exit 1"#),
            Ok(vec![])
        );
        assert_eq!(
            run("echo 'error connecting to api.github.com' >&2; exit 1"),
            Err(LookupError::Failed)
        );
        for error in [
            "echo 'GraphQL: API rate limit exceeded for user ID 123' >&2; exit 1",
            "echo 'HTTP 403: You have exceeded a secondary rate limit.' >&2; exit 1",
            "echo 'HTTP 429 (https://api.github.com/graphql)' >&2; exit 1",
        ] {
            assert_eq!(run(error), Err(LookupError::RateLimited));
        }
    }

    #[test]
    fn pull_request_results_follow_the_project_checkout() {
        let now = Instant::now();
        let mut projects = [project("project", "first")];
        let mut requests = PullRequests::default();
        assert!(record(
            &mut requests,
            &projects,
            0,
            Ok(vec![request(State::Open)]),
            now
        ));

        projects[0].branch = "second".into();
        assert!(requests.for_project(&projects[0]).is_none());
        assert!(requests.next_project(&projects, None, now).is_some());
        assert!(!requests.apply(
            Lookup {
                path: projects[0].path.clone(),
                branch: "first".into(),
                started_at: None,
                result: Ok(vec![request(State::Merged)]),
            },
            &projects,
            now,
        ));
        assert!(record(
            &mut requests,
            &projects,
            0,
            Ok(vec![request(State::Merged)]),
            now
        ));

        projects[0].branch = "first".into();
        assert_eq!(
            requests.for_project(&projects[0]),
            Some((std::slice::from_ref(&request(State::Open)), false))
        );
        assert!(requests.next_project(&projects, Some(0), now).is_none());
    }

    #[test]
    fn all_projects_share_lookup_spacing_and_rate_limit_cooldown() {
        let mut projects = [project("one", "feature"), project("two", "feature")];
        let now = Instant::now();
        let mut requests = PullRequests::default();
        requests.apply(
            Lookup {
                path: projects[0].path.clone(),
                branch: projects[0].branch.clone(),
                started_at: Some(now),
                result: Ok(vec![request(State::Open)]),
            },
            &projects,
            now,
        );
        requests.request_refresh(&projects[1]);
        requests.request_refresh(&projects[1]);
        assert_eq!(requests.refresh_requested.len(), 1);
        let next = now + LOOKUP_SPACING;
        assert!(
            requests
                .next_project(&projects, Some(1), next - Duration::from_secs(1))
                .is_none()
        );
        assert_eq!(
            requests
                .next_project(&projects, None, next)
                .map(|p| &p.path),
            Some(&projects[1].path)
        );

        // A limit still applies to every project if the checkout switched before the result arrived.
        projects[0].branch = "other".into();
        assert!(!requests.apply(
            Lookup {
                path: projects[0].path.clone(),
                branch: "feature".into(),
                started_at: Some(next),
                result: Err(LookupError::RateLimited),
            },
            &projects,
            next,
        ));
        let resume = next + RATE_LIMIT_COOLDOWN;
        assert!(
            requests
                .next_project(&projects, Some(1), resume - Duration::from_secs(1))
                .is_none()
        );
        assert_eq!(
            requests
                .next_project(&projects, None, resume)
                .map(|p| &p.path),
            Some(&projects[1].path)
        );
    }

    #[test]
    fn only_the_active_project_gets_routine_refreshes() {
        let now = Instant::now();
        let projects = [project("open", "branch"), project("merged", "branch")];
        let mut requests = PullRequests::default();
        let next_path = |requests: &PullRequests, active, time| {
            requests
                .next_project(&projects, active, time)
                .map(|p| p.path.as_path())
        };
        assert_eq!(
            next_path(&requests, Some(1), now),
            Some(Path::new("merged"))
        );
        record(
            &mut requests,
            &projects,
            0,
            Ok(vec![request(State::Open)]),
            now,
        );
        record(
            &mut requests,
            &projects,
            1,
            Ok(vec![request(State::Merged)]),
            now,
        );

        let due = now + REFRESH_INTERVAL;
        assert!(next_path(&requests, None, now + MERGED_REFRESH_INTERVAL).is_none());
        assert!(next_path(&requests, Some(0), due - Duration::from_secs(1)).is_none());
        assert_eq!(next_path(&requests, Some(0), due), Some(Path::new("open")));
        assert!(next_path(&requests, Some(1), due).is_none());
        assert_eq!(
            next_path(&requests, Some(1), now + MERGED_REFRESH_INTERVAL),
            Some(Path::new("merged"))
        );

        requests.request_refresh(&projects[1]);
        assert_eq!(
            next_path(&requests, Some(0), due),
            Some(Path::new("merged"))
        );
    }

    #[test]
    fn failures_keep_the_last_status_and_back_off_until_recovery() {
        let now = Instant::now();
        let projects = [project("project", "branch")];
        let mut requests = PullRequests::default();
        record(
            &mut requests,
            &projects,
            0,
            Ok(vec![request(State::Open)]),
            now,
        );

        assert!(record(
            &mut requests,
            &projects,
            0,
            Err(LookupError::Failed),
            now
        ));
        assert_eq!(
            requests.for_project(&projects[0]),
            Some((std::slice::from_ref(&request(State::Open)), true))
        );
        assert!(requests.next_project(&projects, Some(0), now).is_none());
        let retry = now + REFRESH_INTERVAL;
        assert!(requests.next_project(&projects, Some(0), retry).is_some());

        assert!(!record(
            &mut requests,
            &projects,
            0,
            Err(LookupError::Failed),
            retry
        ));
        assert!(
            requests
                .next_project(&projects, Some(0), retry + REFRESH_INTERVAL)
                .is_none()
        );
        let retry = retry + REFRESH_INTERVAL * 2;
        assert!(requests.next_project(&projects, Some(0), retry).is_some());

        assert!(record(
            &mut requests,
            &projects,
            0,
            Ok(vec![request(State::Open)]),
            retry
        ));
        assert_eq!(
            requests.for_project(&projects[0]),
            Some((std::slice::from_ref(&request(State::Open)), false))
        );
        assert_eq!(requests.cached(&projects[0]).unwrap().retry_delay, None);

        assert!(record(&mut requests, &projects, 0, Ok(vec![]), retry));
        assert!(requests.for_project(&projects[0]).is_none());
        assert!(
            requests
                .next_project(&projects, Some(0), retry + MIN_RETRY_DELAY)
                .is_none()
        );
    }
}
