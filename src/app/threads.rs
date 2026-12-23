use super::*;
use crate::cli::ThreadRequest;

/// Longest text a report, or one entry of several turns, puts in the parent's conversation.
const MAX_CHARS: usize = 4000;
/// How long an answered thread may take to run again before it counts as finished.
const ANSWER_GRACE: Duration = Duration::from_secs(3);
const REPORT_OPENING: &str = "Thread report from Agentaps, not from the user:";

/// The last message of a turn, followed by any errors after it.
fn turn_reply(turn: &[ChatEntry]) -> Option<String> {
    let text = |entry: &ChatEntry| entry.transcript_text().trim().to_owned();
    let reply = turn
        .iter()
        .rposition(|entry| entry.role == Role::Agent && !text(entry).is_empty());
    let text = turn[reply.unwrap_or(0)..]
        .iter()
        .filter(|entry| matches!(entry.role, Role::Agent | Role::System))
        .map(text)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    (!text.is_empty()).then_some(text)
}

fn shorten(mut text: String, note: &str) -> String {
    if let Some((end, _)) = text.char_indices().nth(MAX_CHARS) {
        text.truncate(end);
        text.push_str(&format!("\n\n[Shortened. {note}]"));
    }
    text
}

fn read_note(read: &str) -> String {
    format!("`agentaps thread read {read}` prints all of it.")
}

/// Resolves turn numbers that count from 1, or back from the end when negative.
fn turn_range((first, last): (i64, i64), count: usize) -> Option<std::ops::Range<usize>> {
    let position = |turn: i64| {
        if turn < 0 {
            count as i64 + turn
        } else {
            turn - 1
        }
    };
    let start = position(first).max(0) as usize;
    let end = (position(last) + 1).clamp(0, count as i64) as usize;
    (start < end).then_some(start..end)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ThreadState {
    Working,
    NeedsInput,
    Finished,
    Failed,
    Archived,
}

impl ThreadState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::NeedsInput => "needs_input",
            Self::Finished => "finished",
            Self::Failed => "failed",
            Self::Archived => "archived",
        }
    }
}

impl AgentView {
    fn give_work(&mut self, parent: u64, text: String) {
        let thread = self.config.thread.get_or_insert_default();
        thread.parent = parent;
        thread.report_due = true;
        self.prompt_failed = false;
        self.config.prompt_history.push(text.clone());
        self.config.pending_prompts.push(text.into());
    }

    fn thread_state(&self) -> ThreadState {
        if self.config.archived {
            ThreadState::Archived
        } else if self.pending_request_count() > 0 {
            ThreadState::NeedsInput
        } else if self.status == Status::Error || self.prompt_failed {
            ThreadState::Failed
        } else if matches!(self.status, Status::Idle | Status::Done)
            && !self.active_work
            && self.restoring.is_none()
            && !self.config.was_working
            && self.config.pending_prompts.is_empty()
        {
            ThreadState::Finished
        } else {
            ThreadState::Working
        }
    }

    /// Each message to the thread, with everything up to the next one.
    fn thread_turns(&self) -> Vec<&[ChatEntry]> {
        self.messages
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.role == Role::User)
            .map(|(start, _)| {
                let rest = &self.messages[start..];
                let end = rest[1..]
                    .iter()
                    .position(|entry| entry.role == Role::User)
                    .map_or(rest.len(), |next| next + 1);
                &rest[..end]
            })
            .collect()
    }

    fn thread_reply(&self) -> Option<String> {
        turn_reply(
            self.thread_turns()
                .last()
                .copied()
                .unwrap_or(&self.messages),
        )
    }

    fn read_thread(&self, range: Option<(i64, i64)>) -> Result<Value, String> {
        let id = self.config.id;
        let turns = self.thread_turns();
        if self.config.archived && turns.is_empty() {
            return Err(format!(
                "Thread {id} is archived and its conversation isn't loaded. The user can reopen it from the sidebar"
            ));
        }
        if !self.config.archived
            && self.config.session_id.is_some()
            && (self.status == Status::Connecting || self.restoring.is_some())
        {
            return Err(format!(
                "Thread {id} is still loading its conversation. Try again in a moment"
            ));
        }
        let mut result = self.thread_summary();
        result["turns"] = json!(turns.len());
        let Some(range) = range else {
            result["reply"] = json!(self.thread_reply());
            return Ok(result);
        };
        let range = turn_range(range, turns.len()).ok_or_else(|| match turns.len() {
            0 => format!("Thread {id} has no turns yet"),
            count => format!(
                "Thread {id} has no such turns. They run from 1 to {count}, and the first one you ask for can't come after the last"
            ),
        })?;
        let several = range.len() > 1;
        result["conversation"] = range
            .map(|index| {
                let turn = index + 1;
                let text = |text: String| match several {
                    true => shorten(text, &read_note(&format!("{id} {turn} {turn}"))),
                    false => text,
                };
                json!({
                    "turn": turn,
                    "message": text(turns[index][0].transcript_text().trim().to_owned()),
                    "reply": turn_reply(turns[index]).map(text),
                })
            })
            .collect();
        Ok(result)
    }

    fn thread_summary(&self) -> Value {
        json!({
            "id": self.config.id,
            "title": self.config.session_title(),
            "state": self.thread_state().as_str(),
        })
    }

    /// What the parent needs to hear about once while the thread stays in this state.
    fn thread_news(&self, state: ThreadState) -> Vec<String> {
        match state {
            ThreadState::Working => Vec::new(),
            ThreadState::NeedsInput => self
                .permissions
                .iter()
                .map(|permission| &permission.request_id)
                .chain(
                    self.elicitations
                        .iter()
                        .map(|question| &question.request_id),
                )
                .map(Value::to_string)
                .collect(),
            state => vec![state.as_str().into()],
        }
    }

    /// The requests for input that the parent hasn't heard about.
    fn unreported_questions(&self) -> Vec<String> {
        let reported = |id: &Value| {
            self.config
                .thread
                .as_ref()
                .is_some_and(|thread| thread.reported.contains(&id.to_string()))
        };
        let permissions = self
            .permissions
            .iter()
            .filter(|permission| !reported(&permission.request_id))
            .map(|permission| match &permission.description {
                Some(description) => format!("{}\n{description}", permission.title),
                None => permission.title.clone(),
            });
        let questions = self
            .elicitations
            .iter()
            .filter(|question| !reported(&question.request_id))
            .map(|question| {
                std::iter::once(question.message.clone())
                    .chain(
                        question
                            .fields
                            .iter()
                            .map(|field| format!("- {}", field.title)),
                    )
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        permissions.chain(questions).collect()
    }

    /// Whether the thread will pick up earlier work when it runs again.
    fn has_interrupted_work(&self) -> bool {
        self.active_work || self.config.was_working || !self.config.pending_prompts.is_empty()
    }

    fn thread_report(&self, state: ThreadState) -> String {
        let id = self.config.id;
        let outcome = match state {
            ThreadState::Working => "is working",
            ThreadState::NeedsInput => "is waiting for the user's input",
            ThreadState::Finished => "finished",
            ThreadState::Failed => "failed",
            ThreadState::Archived => "was archived before it reported back",
        };
        // An agent can reject a prompt before the turn appears in the conversation.
        let turn = match self.thread_turns().len() {
            turn if turn > 0 && state != ThreadState::Failed => format!(", turn {turn},"),
            _ => String::new(),
        };
        let mut report = format!(
            "{REPORT_OPENING} thread {id} \"{}\"{turn} {outcome}.",
            self.config.session_title().unwrap_or_default()
        );
        let shorten_reply = |reply| shorten(reply, &read_note(&id.to_string()));
        let details = match state {
            ThreadState::NeedsInput => self
                .unreported_questions()
                .into_iter()
                .map(|question| {
                    let note = "The user sees all of it in the thread.";
                    shorten(format!("It asks: {question}"), note)
                })
                .collect(),
            ThreadState::Failed => {
                let errors = self
                    .messages
                    .iter()
                    .rposition(|entry| entry.role != Role::System)
                    .map_or(0, |index| index + 1);
                Vec::from_iter(turn_reply(&self.messages[errors..]).map(shorten_reply))
            }
            _ => Vec::from_iter(self.thread_reply().map(shorten_reply)),
        };
        for text in details {
            report.push_str("\n\n");
            report.push_str(&text);
        }
        report
    }
}

impl Workspace {
    pub(super) fn handle_thread_request(
        &mut self,
        caller: u64,
        request: ThreadRequest,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        match request {
            ThreadRequest::Start { title, task } => self.start_thread(caller, &title, task, cx),
            ThreadRequest::List => Ok(self
                .projects
                .iter()
                .flat_map(|project| &project.agents)
                .filter(|agent| {
                    !agent.config.archived
                        && agent
                            .config
                            .thread
                            .as_ref()
                            .is_some_and(|thread| thread.parent == caller)
                })
                .map(AgentView::thread_summary)
                .collect()),
            ThreadRequest::Read { id, turns } => self.thread_mut(caller, id)?.read_thread(turns),
            ThreadRequest::Send { id, message } => {
                if message.trim().is_empty() {
                    return Err("The message is empty".into());
                }
                let thread = self.thread_mut(caller, id)?;
                if thread.config.archived {
                    return Err(format!(
                        "Thread {id} is archived. The user can reopen it from the sidebar"
                    ));
                }
                if thread.status == Status::Error {
                    return Err(format!(
                        "Thread {id} failed and can't take messages until the user reconnects it"
                    ));
                }
                thread.give_work(caller, message);
                self.persistence.dirty = true;
                cx.notify();
                Ok(json!({"id": id}))
            }
        }
    }

    fn start_thread(
        &mut self,
        caller: u64,
        title: &str,
        task: String,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        if title.trim().is_empty() || task.trim().is_empty() {
            return Err("A thread needs a title and a task".into());
        }
        let location = self
            .agent_location(caller)
            .ok_or("Calling session is unavailable")?;
        let config = &self.projects[location.project_index].agents[location.agent_index].config;
        if config.thread.is_some() {
            return Err("A thread can't start threads".into());
        }
        let (command, name) = (config.command.clone(), config.display_name.clone());
        let (id, agent_index) =
            self.create_agent_for_project(location.project_index, command, name, cx);
        let thread = &mut self.projects[location.project_index].agents[agent_index];
        thread.config.rename_session(title);
        thread.give_work(caller, task);
        self.persistence.dirty = true;
        Ok(json!({"id": id}))
    }

    /// Threads are only reachable from the session that started them.
    fn thread_mut(&mut self, caller: u64, id: u64) -> Result<&mut AgentView, String> {
        self.agent_mut(id)
            .map(|(agent, _)| agent)
            .filter(|agent| {
                agent
                    .config
                    .thread
                    .as_ref()
                    .is_some_and(|thread| thread.parent == caller)
            })
            .ok_or_else(|| format!("This session has no thread {id}"))
    }

    /// Queues a message in the parent about the threads that ended their work or
    /// got stuck. Reports that are still queued go out as one message. Reports
    /// wait while the parent is archived.
    pub(super) fn report_threads(&mut self) -> bool {
        let mut changed = false;
        let mut reports = Vec::new();
        for agent in self
            .projects
            .iter_mut()
            .flat_map(|project| &mut project.agents)
        {
            let state = agent.thread_state();
            let news = agent.thread_news(state);
            let Some(thread) = agent.config.thread.as_mut().filter(|t| t.report_due) else {
                continue;
            };
            if state == ThreadState::Working {
                changed |= !thread.reported.is_empty();
                thread.reported.clear();
            }
            // A question can outlive its turn. The agent then starts a new turn some
            // time after the answer, and looks finished until it does.
            let answered = thread
                .reported
                .iter()
                .any(|reported| reported != "failed" && reported != "archived");
            if state == ThreadState::Finished && answered {
                let now = Instant::now();
                if now < *thread.settles_at.get_or_insert(now + ANSWER_GRACE) {
                    continue;
                }
            } else {
                thread.settles_at = None;
            }
            if news.iter().any(|item| !thread.reported.contains(item)) {
                reports.push((thread.parent, agent.config.id, state, news));
            }
        }
        for (parent, id, state, news) in reports {
            if !self
                .agent_mut(parent)
                .is_some_and(|(parent, _)| !parent.config.archived)
            {
                continue;
            }
            let (agent, _) = self.agent_mut(id).unwrap();
            let report = agent.thread_report(state);
            let report_due = match state {
                ThreadState::Finished => false,
                ThreadState::Failed | ThreadState::Archived => agent.has_interrupted_work(),
                ThreadState::Working | ThreadState::NeedsInput => true,
            };
            let thread = agent.config.thread.as_mut().unwrap();
            thread.report_due = report_due;
            thread.reported = if report_due { news } else { Vec::new() };
            thread.settles_at = None;
            let (parent, _) = self.agent_mut(parent).unwrap();
            match parent.config.pending_prompts.last_mut() {
                Some(queued) if queued.text.starts_with(REPORT_OPENING) => {
                    queued.text.push_str("\n\n");
                    queued.text.push_str(&report);
                }
                _ => parent.config.pending_prompts.push(report.into()),
            }
            changed = true;
        }
        changed
    }
}
