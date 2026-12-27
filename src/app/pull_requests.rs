use super::{ProjectView, SessionLocation};
use crate::session::PullRequestRef;
use gix::{ObjectId, Repository, refs::FullName, refs::FullNameRef, remote::Direction};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    fs::File,
    io::{Read, Seek},
    path::PathBuf,
    process::Command,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

mod batching;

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
    pub title: String,
    pub state: State,
    pub is_draft: bool,
    pub base_ref_name: String,
    head_ref_name: String,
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
}

type LookupResult = Result<PullRequest, LookupError>;
type Batch = Vec<(PullRequestRef, LookupResult)>;

#[derive(PartialEq, Eq)]
struct TrackingTip {
    name: FullName,
    commit: ObjectId,
}

type TrackingTips = [Option<TrackingTip>; 2];

#[derive(Default)]
struct Lookup {
    request: Option<PullRequest>,
    next_check: Option<Instant>,
    retry_delay: Option<Duration>,
}

impl Lookup {
    fn refresh_interval(&self) -> Duration {
        if self
            .request
            .as_ref()
            .is_some_and(|pr| pr.state == State::Merged)
        {
            MERGED_REFRESH_INTERVAL
        } else {
            REFRESH_INTERVAL
        }
    }

    fn update(&mut self, result: LookupResult, now: Instant) -> bool {
        match result {
            Ok(request) => {
                let changed = self.request.as_ref() != Some(&request) || self.retry_delay.is_some();
                self.request = Some(request);
                self.next_check = Some(now + self.refresh_interval());
                self.retry_delay = None;
                changed
            }
            Err(_) => {
                let changed = self.request.is_some() && self.retry_delay.is_none();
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
    // Membership lives on the session. Only metadata and refreshes are shared.
    lookups: HashMap<PullRequestRef, Lookup>,
    tracking_tips: HashMap<PathBuf, HashMap<String, TrackingTips>>,
    refresh_requested: HashSet<PullRequestRef>,
    pending: Option<Receiver<Batch>>,
    next_lookup: Option<Instant>,
}

impl PullRequests {
    pub(super) fn details(&self, id: &PullRequestRef) -> Option<(&PullRequest, bool)> {
        let cached = self.lookups.get(id)?;
        Some((cached.request.as_ref()?, cached.retry_delay.is_some()))
    }

    pub(super) fn request_refresh(&mut self, requests: &[PullRequestRef]) {
        self.refresh_requested.extend(requests.iter().cloned());
    }

    pub(super) fn observe_branch(
        &mut self,
        project: &ProjectView,
        repo: &Repository,
        branch: &FullNameRef,
    ) {
        let Ok(tips) = tracking_tips(repo, branch) else {
            return;
        };
        let name = branch.shorten().to_string();
        match self
            .tracking_tips
            .entry(project.path.clone())
            .or_default()
            .entry(name.clone())
        {
            Entry::Vacant(entry) => {
                entry.insert(tips);
            }
            Entry::Occupied(mut entry) => {
                if entry.get() != &tips {
                    entry.insert(tips);
                    self.refresh_pushed_branch(project, &name);
                }
            }
        }
    }

    pub(super) fn refresh_pushed_branch(&mut self, project: &ProjectView, branch: &str) {
        for agent in &project.agents {
            if agent.config.archived {
                continue;
            }
            for id in &agent.config.pull_requests {
                if self
                    .details(id)
                    .is_some_and(|(pr, _)| pr.head_ref_name == branch)
                {
                    self.refresh_requested.insert(id.clone());
                }
            }
        }
    }

    fn next_batch(
        &self,
        projects: &[ProjectView],
        active: Option<SessionLocation>,
        now: Instant,
    ) -> Vec<PullRequestRef> {
        if self.pending.is_some() || self.next_lookup.is_some_and(|deadline| now < deadline) {
            return Vec::new();
        }
        let mut due = Vec::new();
        for (project_index, project) in projects.iter().enumerate() {
            if project.ssh_host.is_some() {
                continue;
            }
            for (agent_index, agent) in project.agents.iter().enumerate() {
                if agent.config.archived || agent.config.terminal {
                    continue;
                }
                let focused = active
                    == Some(SessionLocation {
                        project_index,
                        agent_index,
                    });
                for id in &agent.config.pull_requests {
                    if self.refresh_requested.contains(id) {
                        due.push((0, id));
                    } else if self.lookups.get(id).is_none_or(|lookup| {
                        focused && lookup.next_check.is_some_and(|deadline| now >= deadline)
                    }) {
                        due.push((if focused { 1 } else { 2 }, id));
                    }
                }
            }
        }
        due.sort_by_key(|(priority, _)| *priority);
        let mut seen = HashSet::new();
        due.into_iter()
            .filter_map(|(_, id)| seen.insert(id).then_some(id))
            .take(batching::MAX_BATCH_SIZE)
            .cloned()
            .collect()
    }

    pub(super) fn schedule(&mut self, projects: &[ProjectView], active: Option<SessionLocation>) {
        let now = Instant::now();
        let batch = self.next_batch(projects, active, now);
        if batch.is_empty() {
            return;
        }
        for id in &batch {
            self.refresh_requested.remove(id);
        }
        self.next_lookup = Some(now + LOOKUP_SPACING);
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(batching::lookup_batch(Command::new("gh"), batch));
        });
    }

    fn apply(&mut self, batch: Batch, now: Instant) -> bool {
        let mut changed = false;
        for (id, result) in batch {
            if matches!(result, Err(LookupError::RateLimited)) {
                self.next_lookup = Some(now + RATE_LIMIT_COOLDOWN);
                self.refresh_requested.insert(id.clone());
            }
            changed |= self.lookups.entry(id).or_default().update(result, now);
        }
        changed
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        let result = match rx.try_recv() {
            Ok(batch) => self.apply(batch, Instant::now()),
            Err(TryRecvError::Disconnected) => false,
            Err(TryRecvError::Empty) => return false,
        };
        self.pending = None;
        result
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

fn is_rate_limit(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("http 429")
        || (lower.contains("rate limit") && (lower.contains("exceed") || lower.contains("reached")))
}

fn run_gh(mut command: Command) -> Result<File, LookupError> {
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
    if !status.success() {
        let mut message = String::new();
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
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::AgentView, session::test_agent};
    use agent_client_protocol_schema::ProtocolVersion;
    use std::path::Path;

    fn reference(number: i32) -> PullRequestRef {
        PullRequestRef {
            owner: "owner".into(),
            repo: "project".into(),
            number,
        }
    }

    fn details(state: State) -> PullRequest {
        PullRequest {
            title: "Test PR".into(),
            state,
            is_draft: false,
            base_ref_name: "main".into(),
            head_ref_name: "feature".into(),
        }
    }

    fn project() -> ProjectView {
        let mut agents = Vec::new();
        for (id, number) in [(1, 42), (2, 43)] {
            let mut controller = test_agent(ProtocolVersion::V1);
            controller.config.id = id;
            controller.config.pull_requests = vec![reference(number)];
            agents.push(AgentView {
                controller,
                elicitations: Vec::new(),
            });
        }
        ProjectView {
            marker: Default::default(),
            path: "project".into(),
            ssh_host: None,
            branch: "feature".into(),
            sync_counts: None,
            agents,
        }
    }

    #[test]
    fn sessions_share_lookups_but_refresh_only_their_own_links() {
        let now = Instant::now();
        let mut projects = [project()];
        let first = Some(SessionLocation {
            project_index: 0,
            agent_index: 0,
        });
        let second = Some(SessionLocation {
            project_index: 0,
            agent_index: 1,
        });
        let mut requests = PullRequests::default();
        projects[0].agents[0]
            .config
            .pull_requests
            .push(reference(44));
        projects[0].agents[1]
            .config
            .pull_requests
            .push(reference(44));
        let batch = requests.next_batch(&projects, second, now);
        assert_eq!(batch, [reference(43), reference(44), reference(42)]);
        requests.apply(
            batch
                .into_iter()
                .map(|id| (id, Ok(details(State::Open))))
                .collect(),
            now,
        );

        projects[0].branch = "other".into();
        assert!(requests.next_batch(&projects, first, now).is_empty());
        requests.request_refresh(&projects[0].agents[1].config.pull_requests);
        let refreshed = requests.next_batch(&projects, first, now);
        assert_eq!(
            HashSet::from_iter(refreshed),
            HashSet::from([reference(43), reference(44)])
        );
        requests.refresh_requested.clear();
        assert_eq!(
            requests.next_batch(&projects, first, now + REFRESH_INTERVAL),
            [reference(42), reference(44)]
        );
        assert!(
            requests
                .next_batch(&projects, None, now + REFRESH_INTERVAL)
                .is_empty()
        );

        projects[0].agents[0].config.pull_requests.clear();
        projects[0].agents[1].config.archived = true;
        assert!(
            requests
                .next_batch(&projects, second, now + REFRESH_INTERVAL)
                .is_empty()
        );
    }

    #[test]
    fn bounds_requests_and_keeps_stale_details_through_a_shared_cooldown() {
        let now = Instant::now();
        let mut projects = [project()];
        projects[0].agents[0].config.pull_requests = (1..=12).map(reference).collect();
        let mut requests = PullRequests::default();
        assert_eq!(
            requests.next_batch(&projects, None, now).len(),
            batching::MAX_BATCH_SIZE
        );
        let id = reference(1);
        requests.apply(vec![(id.clone(), Ok(details(State::Open)))], now);
        requests.next_lookup = Some(now + LOOKUP_SPACING);
        assert!(requests.next_batch(&projects, None, now).is_empty());
        assert!(
            !requests
                .next_batch(&projects, None, now + LOOKUP_SPACING)
                .is_empty()
        );
        assert!(requests.apply(vec![(id.clone(), Err(LookupError::RateLimited))], now));
        assert_eq!(requests.details(&id), Some((&details(State::Open), true)));
        requests.request_refresh(&[reference(43)]);
        assert!(
            requests
                .next_batch(&projects, None, now + REFRESH_INTERVAL)
                .is_empty()
        );
        let next = now + RATE_LIMIT_COOLDOWN;
        assert_eq!(requests.next_batch(&projects, None, next)[0], id);
        assert!(requests.apply(vec![(id.clone(), Ok(details(State::Merged)))], next));
        assert_eq!(
            requests.details(&id),
            Some((&details(State::Merged), false))
        );
        assert_eq!(
            requests.lookups[&id].next_check,
            Some(next + MERGED_REFRESH_INTERVAL)
        );
    }

    #[test]
    fn no_links_or_only_ssh_sessions_need_no_lookups() {
        let mut projects = [project()];
        let requests = PullRequests::default();
        projects[0].ssh_host = Some("server".into());
        assert!(
            requests
                .next_batch(&projects, None, Instant::now())
                .is_empty()
        );
        projects[0].ssh_host = None;
        for agent in &mut projects[0].agents {
            agent.config.pull_requests.clear();
        }
        assert!(
            requests
                .next_batch(&projects, None, Instant::now())
                .is_empty()
        );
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
        let mut project = project();
        project.path = checkout.clone();
        let observe = |requests: &mut PullRequests| {
            let repo = gix::discover(&checkout).unwrap();
            let branch = repo.head_name().unwrap().unwrap();
            requests.observe_branch(&project, &repo, branch.as_ref());
        };

        let mut requests = PullRequests::default();
        let now = Instant::now();
        requests.apply(vec![(reference(42), Ok(details(State::Open)))], now);
        observe(&mut requests);

        commit();
        git(
            &checkout,
            &["push", "-q", "origin", "HEAD:refs/heads/unrelated"],
        );
        observe(&mut requests);
        assert!(requests.refresh_requested.is_empty());

        git(&checkout, &["push", "-q", "origin", "HEAD"]);
        observe(&mut requests);
        assert!(requests.refresh_requested.contains(&reference(42)));
        assert!(requests.refresh_requested.remove(&reference(42)));
        observe(&mut requests);
        assert!(requests.refresh_requested.is_empty());

        commit();
        observe(&mut requests);
        assert!(requests.refresh_requested.is_empty());
        git(
            &checkout,
            &["push", "-qu", "origin", "HEAD:refs/heads/renamed"],
        );
        observe(&mut requests);
        assert!(requests.refresh_requested.contains(&reference(42)));
    }
}
