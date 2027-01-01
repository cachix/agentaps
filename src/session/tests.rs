use super::*;
#[cfg(unix)]
use crate::acp::Event;
#[cfg(unix)]
use std::sync::mpsc;

#[test]
fn archiving_preserves_session_and_queue_but_cancels_recovery_and_work() {
    let mut session = agent(ProtocolVersion::V2);
    session.session_id = Some("saved-harness-session".into());
    session.model = Some("saved-model".into());
    session.log(Role::User, "original request");
    session.config.pending_prompts.push("queued request".into());
    session.config.active_prompt = Some("original request".into());
    session.config.was_working = true;
    session.active_work = true;
    session.awaiting_response = true;
    session.restoring = Some(RestoreMode::Resume);
    session.recovery_due = Some(Instant::now());
    session.pending_model = Some((4, "new model".into()));
    session.oauth_retry = Some(OAuthRetry {
        request: json!({"id":3,"method":"session/prompt"}),
        due: Some(Instant::now()),
        attempted: false,
        accepted: false,
    });
    session.archive();
    let saved = session.snapshot();
    assert!(saved.archived);
    assert_eq!(saved.session_id.as_deref(), Some("saved-harness-session"));
    assert_eq!(saved.model.as_deref(), Some("saved-model"));
    assert!(saved.session_has_activity);
    assert!(!saved.was_working);
    assert!(saved.active_prompt.is_none());
    assert_eq!(saved.pending_prompts, vec![Prompt::from("queued request")]);
    assert_eq!(session.messages.len(), 1);
    assert!(!session.active_work && !session.awaiting_response);
    assert!(session.connection.is_none());
    assert!(session.restoring.is_none() && session.recovery_due.is_none());
    assert!(session.oauth_retry.is_none());
    assert!(!session.setting_pending());
    assert!(!session.start_next_queued_prompt());
    assert_eq!(session.messages.len(), 1);
    assert_eq!(session.config.pending_prompts.len(), 1);
}

#[test]
fn terminal_sessions_keep_their_kind_when_saved_and_reset() {
    let mut config = agent(ProtocolVersion::V2).snapshot();
    config.terminal = true;
    config.command.clear();
    config.display_name = Some("Terminal".into());
    let session = SessionController::new(config, ImageStore::for_tests());
    assert_eq!(session.status, Status::Idle);
    assert!(session.connection.is_none());
    let saved = serde_json::to_vec(&session.snapshot()).unwrap();
    let restored = SessionController::new(
        serde_json::from_slice(&saved).unwrap(),
        ImageStore::for_tests(),
    );
    assert!(restored.config.terminal);
    assert_eq!(restored.name, "Terminal");
    assert_eq!(restored.status, Status::Idle);
    assert!(restored.reset_config(2, Vec::new()).terminal);
}

#[test]
fn older_sessions_default_to_coding_agents() {
    let mut saved = serde_json::to_value(agent(ProtocolVersion::V2).snapshot()).unwrap();
    saved.as_object_mut().unwrap().remove("terminal");
    let config: AgentConfig = serde_json::from_value(saved).unwrap();
    assert!(!config.terminal);
}

#[test]
fn old_sessions_seed_prompt_history_from_messages_and_queue() {
    let mut config = agent(ProtocolVersion::V2).snapshot();
    config.prompt_history.clear();
    config.messages.push(ChatEntry {
        role: Role::User,
        key: None,
        text: "sent".into(),
        images: Vec::new(),
    });
    config.pending_prompts.push("queued".into());
    let restored = SessionController::new(config, ImageStore::for_tests());
    assert_eq!(restored.config.prompt_history, ["sent", "queued"]);
}

#[test]
fn interrupted_turn_waits_for_recovery_before_queued_prompts() {
    let mut config = agent(ProtocolVersion::V1).snapshot();
    config.was_working = true;
    config.prompt_history = vec!["Earlier".into(), "Active request".into(), "Queued".into()];
    config.pending_prompts.push("Queued".into());
    let mut restored = SessionController::new(config, ImageStore::for_tests());
    restored.status = Status::Idle;
    restored.session_id = Some("session-1".into());

    assert!(restored.snapshot().was_working);
    assert!(restored.continuation_prompt().contains("Active request"));
    assert!(!restored.continuation_prompt().contains("Queued"));
    assert!(!restored.start_next_queued_prompt());

    restored.config.prompt_history.push("Continuation".into());
    let saved = serde_json::to_vec(&restored.snapshot()).unwrap();
    let reloaded = SessionController::new(
        serde_json::from_slice(&saved).unwrap(),
        ImageStore::for_tests(),
    );
    assert_eq!(reloaded.messages.len(), restored.messages.len());
    assert!(reloaded.continuation_prompt().contains("Active request"));
    assert!(!reloaded.continuation_prompt().contains("Queued"));
    restored.config.was_working = false;
    assert!(!restored.snapshot().was_working);
}

#[cfg(unix)]
#[test]
fn restored_turn_continues_automatically_before_queued_work() {
    let mut config = agent(ProtocolVersion::V1).snapshot();
    config.was_working = true;
    config.active_prompt = Some("Finish the work".into());
    config.pending_prompts.push("Next task".into());
    let mut restored = SessionController::new(config, ImageStore::for_tests());
    restored.protocol = Some(ProtocolVersion::V1);
    restored.session_id = Some("session-1".into());
    restored.status = Status::Idle;
    let command = vec![
        "/bin/sh".into(),
        "-c".into(),
        "IFS= read -r request; printf '%s\\n' \"$request\"".into(),
    ];
    let (tx, rx) = mpsc::channel();
    restored.connection =
        Some(Connection::spawn(1, &command, Path::new("/"), None, None, tx).unwrap());
    restored.recovery_due = Some(Instant::now() - Duration::from_secs(1));

    assert!(restored.auto_continue_interrupted_turn());
    assert!(restored.active_work);
    assert!(!restored.config.was_working);
    assert_eq!(
        restored.config.active_prompt.as_deref(),
        Some("Finish the work")
    );
    assert_eq!(restored.config.pending_prompts, [Prompt::from("Next task")]);
    assert!(!restored.auto_continue_interrupted_turn());

    let Event::Message { value, .. } = rx.recv_timeout(Duration::from_secs(2)).unwrap() else {
        panic!("Agent did not receive a continuation prompt");
    };
    assert_eq!(value["method"], "session/prompt");
    assert!(
        value["params"]["prompt"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Finish the work")
    );
}

#[test]
fn live_v2_turn_after_restore_does_not_start_a_second_prompt() {
    let mut config = agent(ProtocolVersion::V2).snapshot();
    config.was_working = true;
    config.active_prompt = Some("Finish the work".into());
    let mut restored = SessionController::new(config, ImageStore::for_tests());
    restored.protocol = Some(ProtocolVersion::V2);
    restored.session_id = Some("session-1".into());
    restored.status = Status::Idle;
    restored.recovery_due = Some(Instant::now() - Duration::from_secs(1));

    SessionController::handle_update(
        &mut restored,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"state_update","state":"running"
        }}}),
    );

    assert!(restored.active_work);
    assert!(!restored.config.was_working);
    assert!(restored.recovery_due.is_none());
    assert!(!restored.auto_continue_interrupted_turn());
}

pub(crate) fn agent(protocol: ProtocolVersion) -> SessionController {
    let mut agent = SessionController::new(
        AgentConfig {
            id: 1,
            terminal: false,
            command: vec!["fixture".into()],
            archived: false,
            display_name: None,
            title: None,
            custom_title: None,
            session_id: None,
            model: None,
            context: None,
            pull_requests: Vec::new(),
            messages: Vec::new(),
            available_commands: Vec::new(),
            pending_prompts: Vec::new(),
            active_prompt: None,
            prompt_history: Vec::new(),
            was_working: false,
            session_has_activity: false,
            fork_pending: false,
            fork_source: None,
        },
        ImageStore::for_tests(),
    );
    agent.protocol = Some(protocol);
    agent.session_id = Some("session-1".into());
    agent.status = Status::Working;
    agent.active_work = true;
    agent
}

#[test]
fn pull_requests_follow_completed_replies_snapshots_and_forks() {
    let mut session = agent(ProtocolVersion::V2);
    let update = |session: &mut SessionController, text| {
        session.handle_update(&json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"agent_message_chunk","messageId":"agent-1",
            "content":{"type":"text","text":text}
        }}}));
    };
    update(&mut session, "https://github.com/owner/project/pull/4");
    assert!(session.config.pull_requests.is_empty());
    update(&mut session, "5");
    session.handle_update(&json!({"params":{"sessionId":"session-1","update":{
        "sessionUpdate":"state_update","state":"idle","stopReason":"end_turn"
    }}}));
    assert_eq!(session.config.pull_requests[0].number, 45);

    session.log(Role::Agent, "https://github.com/owner/project/pull/46");
    session.finish_turn(Status::Done);
    assert_eq!(session.config.pull_requests.len(), 2);
    let fork = session.fork_config(2, 0).unwrap();
    assert_eq!(fork.pull_requests, session.config.pull_requests[..1]);
    assert!(session.reset_config(3, Vec::new()).pull_requests.is_empty());

    let saved = serde_json::to_string(&session.snapshot()).unwrap();
    assert!(!saved.contains("https://"));
    let restored = SessionController::new(
        serde_json::from_str(&saved).unwrap(),
        ImageStore::for_tests(),
    );
    assert_eq!(restored.config.pull_requests, session.config.pull_requests);
}

#[test]
fn replay_discovers_links_in_sessions_saved_before_pr_tracking() {
    let mut session = agent(ProtocolVersion::V1);
    session.restoring = Some(RestoreMode::Load);
    session.handle_update(&json!({"params":{"sessionId":"session-1","update":{
        "sessionUpdate":"agent_message_chunk",
        "content":{"type":"text","text":"https://github.com/owner/project/pull/50"}
    }}}));
    session.handle_message(Path::new("/"), &json!({"id":2,"result":{}}));
    assert_eq!(session.config.pull_requests[0].number, 50);
}

#[test]
fn agent_session_titles_update_and_survive_restarts() {
    for protocol in [ProtocolVersion::V1, ProtocolVersion::V2] {
        let mut agent = agent(protocol);
        SessionController::handle_update(
            &mut agent,
            &json!({"params":{"sessionId":"session-1","update":{
                "sessionUpdate":"session_info_update","title":"  Fix   login flow  "
            }}}),
        );
        assert_eq!(agent.config.title.as_deref(), Some("Fix login flow"));

        SessionController::handle_update(
            &mut agent,
            &json!({"params":{"sessionId":"other-session","update":{
                "sessionUpdate":"session_info_update","title":"Unrelated work"
            }}}),
        );
        assert_eq!(agent.config.title.as_deref(), Some("Fix login flow"));

        let restored = SessionController::new(agent.snapshot(), ImageStore::for_tests());
        assert_eq!(restored.config.title.as_deref(), Some("Fix login flow"));

        SessionController::handle_update(
            &mut agent,
            &json!({"params":{"sessionId":"session-1","update":{
                "sessionUpdate":"session_info_update","updatedAt":"2026-09-28T00:00:00Z"
            }}}),
        );
        assert_eq!(agent.config.title.as_deref(), Some("Fix login flow"));

        SessionController::handle_update(
            &mut agent,
            &json!({"params":{"sessionId":"session-1","update":{
                "sessionUpdate":"session_info_update","title":null
            }}}),
        );
        assert!(agent.config.title.is_none());
    }
}

#[test]
fn custom_session_names_override_agent_updates_and_survive_saved_config() {
    for protocol in [ProtocolVersion::V1, ProtocolVersion::V2] {
        let mut agent = agent(protocol);
        agent.config.rename_session("  My   task\nname  ");
        assert_eq!(agent.config.session_title(), Some("My task name"));
        SessionController::handle_update(
            &mut agent,
            &json!({"params":{"sessionId":"session-1","update":{
                "sessionUpdate":"session_info_update","title":"Agent's latest title"
            }}}),
        );
        assert_eq!(agent.config.session_title(), Some("My task name"));

        let saved = serde_json::to_vec(&agent.snapshot()).unwrap();
        let config: AgentConfig = serde_json::from_slice(&saved).unwrap();
        let mut restored = SessionController::new(config, ImageStore::for_tests());
        assert_eq!(restored.config.session_title(), Some("My task name"));
        assert_eq!(
            restored.reset_config(2, Vec::new()).session_title(),
            Some("My task name")
        );
        restored.config.rename_session(" \n\t ");
        assert_eq!(
            restored.config.session_title(),
            Some("Agent's latest title")
        );
        let saved = serde_json::to_value(restored.snapshot()).unwrap();
        assert!(saved.get("custom_title").is_none());
    }
}

#[test]
fn v2_prompt_acknowledgement_is_not_completion() {
    let mut agent = agent(ProtocolVersion::V2);
    agent.awaiting_response = true;
    agent.handle_prompt_response(&json!({"messageId":"user-1"}));
    assert_eq!(agent.status, Status::Working);
    assert!(agent.active_work);
    assert!(agent.awaiting_response);

    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"agent_message","messageId":"agent-1","content":[{"type":"text","text":"Hello"}]
        }}}),
    );
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"agent_message_chunk","messageId":"agent-1","content":{"type":"text","text":" world"}
        }}}),
    );
    assert_eq!(agent.messages.len(), 1);
    assert_eq!(agent.messages[0].text, "Hello world");
    assert!(!agent.awaiting_response);

    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"state_update","state":"idle","stopReason":"end_turn"
        }}}),
    );
    assert_eq!(agent.status, Status::Done);
    assert!(!agent.active_work);
    agent.mark_viewed();
    assert_eq!(agent.status, Status::Idle);
}

#[test]
fn v2_idle_snapshots_preserve_completion_without_repeating_the_stop_reason() {
    let mut agent = agent(ProtocolVersion::V2);
    let idle = json!({"params":{"sessionId":"session-1","update":{
        "sessionUpdate":"state_update","state":"idle","stopReason":"cancelled","background":[]
    }}});
    agent.handle_update(&idle);
    agent.handle_update(&idle);

    assert_eq!(agent.status, Status::Done);
    assert_eq!(agent.messages.len(), 1);
    assert_eq!(agent.messages[0].text, "Stopped: cancelled");
}

#[test]
fn v2_session_setup_applies_slash_commands() {
    let mut agent = agent(ProtocolVersion::V2);
    let path = Path::new("/");
    let new_session = v2::NewSessionResponse::new("session-1").available_commands(vec![
        v2::AvailableCommand::Command(v2::Command::new("review", "Review changes")),
    ]);
    agent.handle_message(path, &json!({"id":2,"result":new_session}));
    assert_eq!(agent.config.available_commands[0].name, "review");

    agent.restoring = Some(RestoreMode::Resume);
    let command = v2::AvailableCommand::Command(v2::Command::new("plan", "Plan work"));
    let resumed_session = v2::ResumeSessionResponse::new().available_commands(vec![command]);
    agent.handle_message(path, &json!({"id":2,"result":resumed_session}));
    assert_eq!(agent.config.available_commands.len(), 1);
    assert_eq!(agent.config.available_commands[0].name, "plan");

    agent.restoring = Some(RestoreMode::Resume);
    agent.handle_message(path, &json!({"id":2,"result":{"availableCommands":[]}}));
    assert!(agent.config.available_commands.is_empty());
}

#[test]
fn v1_prompt_response_still_completes_turn() {
    let mut agent = agent(ProtocolVersion::V1);
    agent.handle_prompt_response(&json!({"stopReason":"end_turn"}));
    assert_eq!(agent.status, Status::Done);
    assert!(!agent.active_work);
}

#[test]
fn v1_prompt_error_releases_turn_and_unlocks_input() {
    let mut agent = agent(ProtocolVersion::V1);
    agent.awaiting_response = true;
    agent.config.active_prompt = Some("Do the thing".into());

    agent.handle_message(
        Path::new("/"),
        &json!({"jsonrpc":"2.0","id":3,"error":{"code":-32603,"message":"Authentication required"}}),
    );

    assert_eq!(agent.status, Status::Error);
    assert!(!agent.active_work);
    assert!(!agent.awaiting_response);
    assert!(agent.config.active_prompt.is_none());
    assert!(!agent.snapshot().was_working);
    assert!(
        agent
            .messages
            .iter()
            .any(|entry| entry.text == "ACP error: Authentication required")
    );
}

#[test]
fn resetting_context_reuses_agent_settings_without_reusing_session_state() {
    let mut previous = agent(ProtocolVersion::V2);
    previous.config.display_name = Some("Example agent".into());
    previous.config.title = Some("Earlier task".into());
    previous.config.session_id = Some("session-1".into());
    previous.config.pending_prompts.push("Queued work".into());
    previous.model = Some("Example model".into());
    previous.context = Some((42, 100));
    previous.log(Role::User, "Earlier request");
    previous.upsert_message(
        Role::Agent,
        "reply-1",
        Some(&json!([{"type":"text","text":"Earlier reply"}])),
        false,
    );

    let mut history = previous.messages.clone();
    history.push(ChatEntry {
        role: Role::ContextReset,
        key: None,
        text: "Context reset".into(),
        images: Vec::new(),
    });
    let config = previous.reset_config(2, history);
    assert_eq!(config.id, 2);
    assert_eq!(config.command, previous.config.command);
    assert_eq!(config.display_name, previous.config.display_name);
    assert!(config.title.is_none());
    assert_eq!(config.session_id, None);
    assert_eq!(config.model, None);
    assert_eq!(config.context, None);
    assert!(config.pending_prompts.is_empty());
    assert!(!config.session_has_activity);

    let saved = serde_json::to_vec(&config).unwrap();
    let restored: AgentConfig = serde_json::from_slice(&saved).unwrap();
    assert!(restored.messages.is_empty());
    let mut reset = SessionController::new(config, ImageStore::for_tests());
    assert_eq!(reset.status, Status::Connecting);
    assert_eq!(reset.session_id, None);
    assert_eq!(reset.messages.len(), 3);
    assert_eq!(reset.messages[2].role, Role::ContextReset);
    assert!(reset.messages.iter().all(|entry| entry.key.is_none()));
    reset.upsert_message(
        Role::Agent,
        "reply-1",
        Some(&json!([{"type":"text","text":"New reply"}])),
        false,
    );
    assert_eq!(reset.messages.len(), 4);
    assert_eq!(reset.messages[1].text, "Earlier reply");
    assert_eq!(reset.messages[3].text, "New reply");
    assert_eq!(previous.messages.len(), 2);
}

#[test]
fn fork_copies_history_through_selected_response_without_source_session_state() {
    let mut source = agent(ProtocolVersion::V2);
    source.config.title = Some("Original task".into());
    source.config.pending_prompts.push("Queued work".into());
    source.log(Role::User, "First question");
    source.upsert_message(
        Role::Agent,
        "first-reply",
        Some(&json!([{"type":"text","text":"First answer"}])),
        false,
    );
    source.log(Role::User, "Later question");
    source.log(Role::Agent, "Later answer");

    let config = source.fork_config(2, 1).unwrap();
    assert_eq!(config.id, 2);
    assert_eq!(config.session_id, None);
    assert!(config.title.is_none());
    assert_eq!(config.messages.len(), 2);
    assert_eq!(config.messages[1].text, "First answer");
    assert!(config.messages.iter().all(|entry| entry.key.is_none()));
    assert_eq!(config.prompt_history, ["First question"]);
    assert!(config.pending_prompts.is_empty());
    assert!(config.fork_pending);
    assert!(source.fork_config(3, 0).is_none());
    assert_eq!(source.messages.len(), 4);

    let restored: AgentConfig =
        serde_json::from_slice(&serde_json::to_vec(&config).unwrap()).unwrap();
    assert!(restored.fork_pending);
}

#[test]
#[cfg(unix)]
fn fork_supplies_only_active_conversation_to_first_prompt() {
    let mut source = agent(ProtocolVersion::V1);
    source.log(Role::User, "Old question");
    source.log(Role::ContextReset, "Context reset");
    source.log(Role::User, "Current question");
    source.log(Role::Tool, "Reading file");
    source.log(Role::Agent, "Current answer");
    let config = source.fork_config(2, 4).unwrap();
    let mut fork = SessionController::new(config, ImageStore::for_tests());
    fork.protocol = Some(ProtocolVersion::V1);
    fork.session_id = Some("fork-session".into());
    let command = vec![
        "/bin/sh".into(),
        "-c".into(),
        "while IFS= read -r line; do printf '%s\\n' \"$line\"; done".into(),
    ];
    let (events_tx, events_rx) = mpsc::channel();
    fork.connection =
        Some(Connection::spawn(2, &command, Path::new("/"), None, None, events_tx).unwrap());

    fork.start_prompt("New direction".into()).unwrap();
    let Event::Message { value, .. } = events_rx.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("agent disconnected before receiving fork prompt");
    };
    let sent = value["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(sent.contains("Current question"));
    assert!(sent.contains("Current answer"));
    assert!(sent.contains("New direction"));
    assert!(!sent.contains("Old question"));
    assert!(!sent.contains("Reading file"));
    assert!(!fork.config.fork_pending);

    fork.handle_prompt_response(&json!({"stopReason":"end_turn"}));
    fork.start_prompt("Follow-up".into()).unwrap();
    let Event::Message { value, .. } = events_rx.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("agent disconnected before receiving follow-up");
    };
    assert_eq!(value["params"]["prompt"][0]["text"], "Follow-up");
}

#[test]
fn model_and_context_follow_acp_session_updates() {
    let mut agent = agent(ProtocolVersion::V1);
    let options = json!([
        {"id":"model","category":"model","currentValue":"default",
            "options":[{"value":"default","name":"Default","description":"Opus (1M context)"}]},
        {"configId":"thought_level","category":"thought_level","type":"select",
            "currentValue":"high","options":[{"value":"high","name":"High"}]}
    ]);
    assert_eq!(model_option(&options).unwrap().label(), "Opus (1M context)");
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"config_option_update","configOptions":options
        }}}),
    );
    assert_eq!(agent.model.as_deref(), Some("Opus (1M context)"));
    assert_eq!(agent.effort_option.as_ref().unwrap().label(), "High");
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"usage_update","used":42_000,"size":200_000
        }}}),
    );
    assert_eq!(agent.context, Some((42_000, 200_000)));
}

#[test]
fn compaction_updates_keep_one_visible_entry_at_the_original_position() {
    let mut agent = agent(ProtocolVersion::V2);
    let update = |id: &str, status: Option<Value>| {
        let mut update = json!({"sessionUpdate":"compaction_update","compactionId":id});
        if let Some(status) = status {
            update["status"] = status;
        }
        json!({"params":{"sessionId":"session-1","update":update}})
    };

    agent.handle_update(&update("first", Some(json!("in_progress"))));
    assert_eq!(agent.messages[0].role, Role::ContextCompaction);
    assert_eq!(agent.messages[0].text, "Compacting context…");
    agent.log(Role::Agent, "Later message");
    agent.handle_update(&update("first", Some(json!("completed"))));
    agent.handle_update(&update("first", None));
    assert_eq!(agent.messages.len(), 2);
    assert_eq!(agent.messages[0].text, "Context compacted");
    assert_eq!(agent.messages[1].text, "Later message");

    agent.handle_update(&update("second", Some(json!("failed"))));
    assert_eq!(agent.messages[2].text, "Context compaction failed");
    agent.handle_update(&update("second", Some(Value::Null)));
    assert_eq!(agent.messages[2].text, "Compacting context…");
    agent.handle_update(&update("second", Some(json!("cancelled"))));
    assert_eq!(agent.messages.len(), 3);
    assert_eq!(agent.messages[2].text, "Context compaction cancelled");
}

#[test]
fn model_options_support_grouped_choices_and_acp_selection() {
    let options = json!([
        {"configId":"thought_level","category":"thought_level","type":"select",
            "currentValue":"low","options":[{"value":"low","name":"Low"}]},
        {"configId":"provider_model","category":"model","type":"select",
            "currentValue":"model-b","options":[
                {"groupId":"fast","name":"Fast","options":[{"value":"model-a","name":"Model A"}]},
                {"groupId":"strong","name":"Strong","options":[{"value":"model-b","name":"Model B"}]}
            ]}
    ]);
    let option = model_option(&options).unwrap();
    assert_eq!(option.id, "provider_model");
    assert_eq!(option.label(), "Model B");
    assert_eq!(option.choices.len(), 2);
    assert_eq!(
        set_config_option_request(7, "session-1", &option, "model-a"),
        json!({"jsonrpc":"2.0","id":7,"method":"session/set_config_option","params":{
            "sessionId":"session-1","configId":"provider_model","type":"id","value":"model-a"
        }})
    );
    let effort = effort_option(&options).unwrap();
    assert_eq!(effort.id, "thought_level");
    assert_eq!(effort.label(), "Low");
    assert_eq!(
        set_config_option_request(8, "session-1", &effort, "low")["params"]["configId"],
        "thought_level"
    );
}

#[test]
fn mode_follows_agent_config_option_and_mode_updates() {
    let mut agent = agent(ProtocolVersion::V2);
    let options = json!([
        {"id":"mode","name":"Mode","category":"mode","type":"select","currentValue":"default",
            "options":[{"value":"default","name":"Manual"},{"value":"acceptEdits","name":"Accept edits"},
                {"value":"auto","name":"Auto"}]}
    ]);
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"config_option_update","configOptions":options
        }}}),
    );
    let mode = agent.mode_option.as_ref().unwrap();
    assert_eq!(mode.label(), "Manual");
    assert_eq!(mode.choices.len(), 3);
    assert_eq!(
        mode_request(7, "session-1", mode, false, "auto"),
        json!({"jsonrpc":"2.0","id":7,"method":"session/set_config_option","params":{
            "sessionId":"session-1","configId":"mode","type":"id","value":"auto"
        }})
    );
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"current_mode_update","currentModeId":"acceptEdits"
        }}}),
    );
    assert_eq!(agent.mode_option.as_ref().unwrap().label(), "Accept edits");
}

#[test]
fn plan_toggle_follows_collaboration_mode_option() {
    let mut agent = agent(ProtocolVersion::V2);
    let options = json!([
        {"id":"mode","category":"mode","type":"select","currentValue":"agent",
            "options":[{"value":"read-only","name":"Read-only"},{"value":"agent","name":"Auto review"}]},
        {"id":"collaboration_mode","name":"Collaboration mode","category":"collaboration_mode",
            "type":"select","currentValue":"default",
            "options":[{"value":"default","name":"Default"},{"value":"plan","name":"Plan"}]}
    ]);
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"config_option_update","configOptions":options
        }}}),
    );
    assert_eq!(agent.mode_option.as_ref().unwrap().label(), "Auto review");
    let plan = agent.plan_toggle().unwrap();
    assert!(!plan.active);
    assert_eq!(plan.next, "plan");
    agent.collaboration_option.as_mut().unwrap().current = "plan".into();
    let plan = agent.plan_toggle().unwrap();
    assert!(plan.active);
    assert_eq!(plan.next, "default");
    // Agents without a plan choice get no toggle.
    agent.collaboration_option = collaboration_option(&json!([
        {"id":"collaboration_mode","category":"collaboration_mode","currentValue":"pair",
            "options":[{"value":"pair","name":"Pair"}]}
    ]));
    assert!(agent.plan_toggle().is_none());
}

#[test]
fn session_modes_are_used_when_agent_has_no_mode_config_option() {
    let mut agent = agent(ProtocolVersion::V1);
    update_session_modes(
        &mut agent,
        &json!({"currentModeId":"default","availableModes":[
            {"id":"default","name":"Default"},{"id":"yolo","name":"YOLO"}
        ]}),
    );
    assert!(agent.legacy_modes);
    let mode = agent.mode_option.as_ref().unwrap();
    assert_eq!(mode.label(), "Default");
    assert_eq!(
        mode_request(3, "session-1", mode, true, "yolo"),
        json!({"jsonrpc":"2.0","id":3,"method":"session/set_mode","params":{
            "sessionId":"session-1","modeId":"yolo"
        }})
    );
    // Config options without a mode keep the session's mode list.
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"config_option_update","configOptions":[]
        }}}),
    );
    assert_eq!(agent.mode_option.as_ref().unwrap().label(), "Default");
}

#[test]
fn reasoning_effort_is_detected_in_model_config_options() {
    let options = json!([
        {"configId":"temperature","category":"model_config","name":"Temperature",
            "type":"select","currentValue":"balanced","options":[{"value":"balanced","name":"Balanced"}]},
        {"configId":"reasoning_effort","category":"model_config","name":"Reasoning effort",
            "type":"select","currentValue":"high","options":[{"value":"low","name":"Low"},
                {"value":"high","name":"High"}]}
    ]);
    let effort = effort_option(&options).unwrap();
    assert_eq!(effort.id, "reasoning_effort");
    assert_eq!(effort.label(), "High");
}

#[test]
fn session_references_and_pending_work_survive_without_local_history() {
    let mut agent = agent(ProtocolVersion::V2);
    agent.model = Some("Example Model".into());
    agent.context = Some((3_000, 64_000));
    agent.log(Role::User, "Please check the build");
    agent.log(Role::Tool, "cargo test · completed");
    agent.config.pending_prompts.push("Follow up next".into());
    let saved = agent.snapshot();
    let encoded = serde_json::to_vec(&saved).unwrap();
    let restored = SessionController::new(
        serde_json::from_slice(&encoded).unwrap(),
        ImageStore::for_tests(),
    );
    assert_eq!(restored.config.session_id.as_deref(), Some("session-1"));
    assert_eq!(restored.model.as_deref(), Some("Example Model"));
    assert_eq!(restored.context, Some((3_000, 64_000)));
    let value: Value = serde_json::from_slice(&encoded).unwrap();
    assert!(value.get("messages").is_none());
    assert!(value.get("prompt_history").is_none());
    assert!(
        restored
            .messages
            .iter()
            .all(|entry| entry.role == Role::System)
    );
    assert_eq!(restored.config.prompt_history, ["Follow up next"]);
    assert_eq!(
        restored.config.pending_prompts,
        vec![Prompt::from("Follow up next")]
    );
}

#[test]
fn queued_prompt_stays_saved_when_agent_cannot_send_it() {
    let mut agent = agent(ProtocolVersion::V2);
    agent.config.pending_prompts.push("Next request".into());
    assert!(!agent.start_next_queued_prompt());
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"state_update","state":"idle","stopReason":"end_turn"
        }}}),
    );
    assert!(agent.start_next_queued_prompt());
    assert_eq!(agent.status, Status::Error);
    assert_eq!(
        agent.config.pending_prompts,
        vec![Prompt::from("Next request")]
    );
}

#[cfg(unix)]
#[test]
fn claude_refresh_lock_retries_prompt_once_without_duplicating_user_message() {
    let mut agent = agent(ProtocolVersion::V1);
    let command = vec![
        "/bin/sh".into(),
        "-c".into(),
        "while IFS= read -r line; do printf '%s\\n' \"$line\"; done".into(),
    ];
    let (events_tx, events_rx) = mpsc::channel();
    agent.connection =
        Some(Connection::spawn(1, &command, Path::new("/"), None, None, events_tx).unwrap());
    agent.start_prompt("Please help".into()).unwrap();
    let Event::Message { value: first, .. } =
        events_rx.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("agent did not receive first prompt");
    };
    let lock_error = "Failed to refresh OAuth token: another Claude Code process is refreshing it or exited mid-refresh";
    assert!(agent.defer_oauth_retry(3, lock_error));
    assert!(!agent.retry_oauth_request());
    agent.oauth_retry.as_mut().unwrap().due = Some(Instant::now() - Duration::from_secs(1));
    assert!(agent.retry_oauth_request());
    let Event::Message { value: second, .. } =
        events_rx.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("agent did not receive retried prompt");
    };
    assert_eq!(second["params"], first["params"]);
    assert_ne!(second["id"], first["id"]);
    assert_eq!(agent.config.active_prompt.as_deref(), Some("Please help"));
    assert_eq!(
        agent
            .messages
            .iter()
            .filter(|entry| entry.role == Role::User)
            .count(),
        1
    );
    assert!(!agent.defer_oauth_retry(4, lock_error));
}

#[test]
fn claude_refresh_lock_does_not_retry_after_agent_output() {
    let mut agent = agent(ProtocolVersion::V2);
    agent.remember_auth_request(json!({"jsonrpc":"2.0","id":3,"method":"session/prompt"}));
    agent.awaiting_response = false;
    assert!(!agent.defer_oauth_retry(
        3,
        "Failed to refresh OAuth token: another Claude Code process is refreshing it or exited mid-refresh"
    ));
    assert!(agent.oauth_retry.as_ref().unwrap().due.is_none());
}

#[test]
fn claude_expired_login_stops_failed_turn_and_waits_for_sign_in() {
    for protocol in [ProtocolVersion::V1, ProtocolVersion::V2] {
        let mut agent = agent(protocol);
        agent.config.command = vec!["claude-agent-acp".into()];
        agent.active_work = true;
        agent.awaiting_response = true;
        agent.config.was_working = true;
        agent.config.active_prompt = Some("Review this PR".into());
        agent.config.pending_prompts.push("Next request".into());
        agent.handle_message(Path::new("/"), &json!({"id":3,"error":{
            "code":-32603,
            "message":"Internal error: Failed to authenticate: OAuth session expired and could not be refreshed"
        }}));
        assert!(agent.auth_required);
        assert!(!agent.active_work);
        assert!(!agent.awaiting_response);
        assert!(!agent.config.was_working);
        assert!(agent.config.active_prompt.is_none());
        assert!(!agent.start_next_queued_prompt());
        assert_eq!(agent.config.pending_prompts.len(), 1);
        assert!(agent.start_prompt("Try again".into()).is_err());
        let text = &agent.messages.last().unwrap().text;
        assert!(text.contains("Click Sign in to Claude"));
        assert!(text.contains("Original error: ACP error:"));
    }
}

#[test]
fn claude_refresh_lock_does_not_replay_accepted_v2_message() {
    let mut agent = agent(ProtocolVersion::V2);
    agent.awaiting_response = true;
    agent.remember_auth_request(json!({"jsonrpc":"2.0","id":3,"method":"session/prompt"}));
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"user_message","messageId":"user-1","content":[{"type":"text","text":"Please help"}]
        }}}),
    );
    assert!(!agent.defer_oauth_retry(
        3,
        "Failed to refresh OAuth token: another Claude Code process is refreshing it or exited mid-refresh"
    ));
}

#[cfg(unix)]
#[test]
fn claude_refresh_lock_retries_session_setup() {
    let mut agent = agent(ProtocolVersion::V2);
    agent.status = Status::Connecting;
    let command = vec![
        "/bin/sh".into(),
        "-c".into(),
        "while IFS= read -r line; do printf '%s\\n' \"$line\"; done".into(),
    ];
    let (events_tx, events_rx) = mpsc::channel();
    agent.connection =
        Some(Connection::spawn(1, &command, Path::new("/"), None, None, events_tx).unwrap());
    SessionController::start_new_session(&mut agent, Path::new("/"));
    let Event::Message { value: first, .. } =
        events_rx.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("agent did not receive session setup");
    };
    assert!(agent.defer_oauth_retry(
        2,
        "Failed to refresh OAuth token: another Claude Code process is refreshing it or exited mid-refresh"
    ));
    agent.oauth_retry.as_mut().unwrap().due = Some(Instant::now() - Duration::from_secs(1));
    assert!(agent.retry_oauth_request());
    let Event::Message { value: second, .. } =
        events_rx.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("agent did not receive retried session setup");
    };
    assert_eq!(second, first);
    assert_eq!(agent.status, Status::Connecting);
}

#[test]
fn claude_refresh_lock_wait_ignores_failed_turn_idle_update() {
    let mut agent = agent(ProtocolVersion::V2);
    agent.awaiting_response = true;
    agent.remember_auth_request(json!({"jsonrpc":"2.0","id":3,"method":"session/prompt"}));
    assert!(agent.defer_oauth_retry(
        3,
        "Failed to refresh OAuth token: another Claude Code process is refreshing it or exited mid-refresh"
    ));
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"state_update","state":"idle","stopReason":"end_turn"
        }}}),
    );
    assert!(agent.active_work);
    assert!(agent.awaiting_response);
}

#[test]
#[cfg(unix)]
fn queued_prompts_reach_the_agent_in_order_after_each_turn() {
    let mut agent = agent(ProtocolVersion::V1);
    let command = vec![
        "/bin/sh".into(),
        "-c".into(),
        "while IFS= read -r line; do printf '%s\\n' \"$line\"; done".into(),
    ];
    let (events_tx, events_rx) = mpsc::channel();
    agent.connection =
        Some(Connection::spawn(1, &command, Path::new("/"), None, None, events_tx).unwrap());
    agent.config.pending_prompts = vec!["First".into(), "!printf '%s' hi".into()];

    assert!(!agent.start_next_queued_prompt());
    agent.handle_prompt_response(&json!({"stopReason":"end_turn"}));
    for (original, expected) in [
        ("First", "First"),
        (
            "!printf '%s' hi",
            "Run this shell command exactly as written, then report its output:\n\nprintf '%s' hi",
        ),
    ] {
        assert!(agent.start_next_queued_prompt());
        let Event::Message { value, .. } = events_rx.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("agent disconnected before receiving queued prompt");
        };
        assert_eq!(value["params"]["prompt"][0]["text"], expected);
        assert_eq!(agent.messages.last().unwrap().text, original);
        agent.handle_prompt_response(&json!({"stopReason":"end_turn"}));
    }
    assert!(agent.config.pending_prompts.is_empty());
}

#[test]
fn restoration_respects_v1_capabilities() {
    assert_eq!(
        restore_mode(ProtocolVersion::V2, &json!({})),
        Some(RestoreMode::Resume)
    );
    assert_eq!(
        restore_mode(
            ProtocolVersion::V1,
            &json!({"agentCapabilities":{"sessionCapabilities":{"resume":{}},"loadSession":true}})
        ),
        Some(RestoreMode::Load)
    );
    assert_eq!(
        restore_mode(
            ProtocolVersion::V1,
            &json!({"agentCapabilities":{"loadSession":true}})
        ),
        Some(RestoreMode::Load)
    );
    assert_eq!(
        restore_mode(
            ProtocolVersion::V1,
            &json!({"agentCapabilities":{"sessionCapabilities":{"resume":{}}}})
        ),
        Some(RestoreMode::Resume)
    );
    assert_eq!(restore_mode(ProtocolVersion::V1, &json!({})), None);
}

#[test]
fn v1_load_replays_user_agent_and_tool_history() {
    let mut agent = agent(ProtocolVersion::V1);
    agent.restoring = Some(RestoreMode::Load);
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"user_message_chunk","content":{"type":"text","text":"Saved request"}
        }}}),
    );
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"user_message_chunk","content":{"type":"text",
                "text":"agentaps://skills/agentaps/SKILL.md\n<context ref=\"agentaps://skills/agentaps/SKILL.md\">\nOlder instructions\n</context>"}
        }}}),
    );
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Saved reply"}
        }}}),
    );
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"tool_call","toolCallId":"tool-1","title":"Read file","status":"completed"
        }}}),
    );
    agent.handle_message(Path::new("/"), &json!({"id":2,"result":{}}));
    assert_eq!(agent.messages.len(), 3);
    assert_eq!(agent.messages[0].text, "Saved request");
    assert_eq!(agent.messages[1].text, "Saved reply");
    assert_eq!(agent.messages[2].role, Role::Tool);
    assert_eq!(agent.config.prompt_history, ["Saved request"]);
}

#[test]
fn empty_sessions_are_not_restored() {
    let mut agent = agent(ProtocolVersion::V2);
    agent.active_work = false;
    agent.log(Role::System, "A prior restore attempt failed");
    assert!(!agent.has_restorable_activity());
    agent.log(Role::User, "Continue this conversation");
    assert!(agent.has_restorable_activity());
}

#[cfg(unix)]
fn echo_requests(agent: &mut SessionController) -> mpsc::Receiver<Event> {
    let (tx, rx) = mpsc::channel();
    agent.connection = Some(
        Connection::spawn(
            agent.config.id,
            &[
                "/bin/sh".into(),
                "-c".into(),
                "while IFS= read -r request; do printf '%s\\n' \"$request\"; done".into(),
            ],
            Path::new("/"),
            None,
            None,
            tx,
        )
        .unwrap(),
    );
    rx
}

#[cfg(unix)]
fn next_request(rx: &mpsc::Receiver<Event>) -> Value {
    match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
        Event::Message { value, .. } => value,
        other => panic!("Unexpected agent event: {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn account_quota_is_negotiated_and_uses_full_connection_snapshots() {
    let path = Path::new("/");
    for (version, capabilities_key) in [
        (ProtocolVersion::V1, "agentCapabilities"),
        (ProtocolVersion::V2, "capabilities"),
    ] {
        let mut agent = agent(version);
        let incoming = echo_requests(&mut agent);
        let mut initialize = json!({"protocolVersion": version, "info": {
            "name": "fixture", "version": "0.0.0"
        }});
        initialize[capabilities_key] = json!({"session":{}, "quota":{}});
        agent.handle_message(path, &json!({"id":1, "result":initialize}));
        let request = next_request(&incoming);
        assert_eq!(request["method"], "quota/status");
        assert_eq!(request["params"], json!({}));
        assert_eq!(next_request(&incoming)["method"], "session/new");

        let mut snapshot = json!({"pools":[{"poolId":"plan","meters":[{
            "meterId":"short", "usedPercent":42.5, "resetsAt":"2026-10-06T18:00:00Z"
        }]}]});
        agent.status = Status::Working;
        agent.active_work = true;
        if version == ProtocolVersion::V1 {
            agent.handle_message(path, &json!({"id":request["id"], "result":snapshot}));
            let meter = &agent.quota.as_ref().unwrap().pools[0].meters[0];
            assert_eq!(meter.remaining_percent(), Some(57.5));
            assert_eq!(meter.resets_at.as_deref(), Some("2026-10-06T18:00:00Z"));
        } else {
            agent.handle_message(
                path,
                &json!({"id":request["id"], "error":{"code":-32000,"message":"Sign in required"}}),
            );
            assert!(agent.quota.as_ref().unwrap().pools.is_empty());
        }
        assert_eq!(agent.status, Status::Working);
        assert!(agent.active_work);

        snapshot["pools"][0]["meters"][0]["usedPercent"] = json!(90);
        agent.handle_message(
            path,
            &json!({"method":"quota/status_update", "params":snapshot}),
        );
        assert_eq!(
            agent.quota.as_ref().unwrap().pools[0].meters[0].remaining_percent(),
            Some(10.)
        );

        agent.handle_message(
            path,
            &json!({"method":"quota/status_update", "params":{"pools":[]}}),
        );
        assert!(agent.quota.as_ref().unwrap().pools.is_empty());
        agent.disconnected("Fixture stopped".into());
        assert!(agent.quota.is_none());
    }
}

#[cfg(unix)]
#[test]
fn local_session_skill_is_supplied_during_setup_when_supported() {
    for version in [ProtocolVersion::V1, ProtocolVersion::V2] {
        for supported in [false, true] {
            let mut agent = agent(version);
            let incoming = echo_requests(&mut agent);
            let capability = if supported {
                json!({"systemPrompt":{}})
            } else {
                json!({})
            };
            let initialize = match version {
                ProtocolVersion::V1 => json!({
                    "protocolVersion":1,"agentCapabilities":{"sessionCapabilities":capability}
                }),
                _ => json!({
                    "protocolVersion":2,"info":{"name":"fixture","version":"1"},
                    "capabilities":{"session":capability}
                }),
            };
            agent.handle_message(Path::new("/"), &json!({"id":1,"result":initialize}));
            let request = next_request(&incoming);
            assert_eq!(request["method"], "session/new");
            let params = &request["params"];
            let has_system_prompt = match version {
                ProtocolVersion::V1 => serde_json::from_value::<
                    agent_client_protocol_schema::v1::NewSessionRequest,
                >(params.clone())
                .unwrap()
                .system_prompt
                .is_some(),
                _ => serde_json::from_value::<v2::NewSessionRequest>(params.clone())
                    .unwrap()
                    .system_prompt
                    .is_some(),
            };
            assert_eq!(has_system_prompt, supported);
            if supported {
                assert_eq!(params["systemPrompt"]["mode"], "append");
                assert!(
                    params["systemPrompt"]["content"][0]["text"]
                        .as_str()
                        .unwrap()
                        .contains("agentaps new-session")
                );
            } else {
                assert!(params.get("systemPrompt").is_none());
            }
            agent.handle_message(
                Path::new("/"),
                &json!({"id":2,"result":{"sessionId":"session-1"}}),
            );
            agent.start_prompt("Open a new session".into()).unwrap();
            assert_eq!(
                next_request(&incoming)["params"]["prompt"],
                json!([{"type":"text","text":"Open a new session"}])
            );

            let restore_mode = match version {
                ProtocolVersion::V1 => RestoreMode::Load,
                _ => RestoreMode::Resume,
            };
            SessionController::resume_session(
                &mut agent,
                Path::new("/"),
                restore_mode,
                "session-1".into(),
            );
            let resume = next_request(&incoming);
            assert_eq!(
                resume["params"].get("systemPrompt"),
                params.get("systemPrompt")
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn context_reset_keeps_live_agent_and_restores_settings_before_prompts() {
    for protocol in [ProtocolVersion::V1, ProtocolVersion::V2] {
        let mut session = agent(protocol);
        session.accepts_system_prompt = true;
        session.active_work = false;
        session.status = Status::Idle;
        session.config.title = Some("My task".into());
        session.config.custom_title = Some("My session".into());
        session.context = Some((42, 100));
        session.log(Role::User, "Old context");
        session.config.prompt_history.push("Old context".into());
        session.config.pending_prompts.push("Next task".into());
        let mut options = json!([
            {"id":"model","category":"model","currentValue":"strong",
                "options":[{"value":"default","name":"Default"},{"value":"strong","name":"Strong"}]},
            {"id":"reasoning_effort","currentValue":"high",
                "options":[{"value":"low","name":"Low"},{"value":"high","name":"High"}]},
            {"id":"mode","category":"mode","currentValue":"auto",
                "options":[{"value":"default","name":"Default"},{"value":"auto","name":"Auto"}]},
            {"id":"collaboration_mode","currentValue":"plan",
                "options":[{"value":"default","name":"Default"},{"value":"plan","name":"Plan"}]}
        ]);
        update_config_options(&mut session, &options);
        let rx = echo_requests(&mut session);
        session.next_request_id = 20;
        session.reset_context(Path::new("/")).unwrap();
        let reset = next_request(&rx);
        assert_eq!(reset["method"], "session/new");
        assert_eq!(reset["params"]["systemPrompt"]["mode"], "append");
        assert_eq!(session.config.id, 1);
        assert_eq!(session.config.session_title(), None);
        assert_eq!(session.config.custom_title, None);
        assert_eq!(session.config.title, None);
        assert_eq!(session.config.prompt_history, ["Old context"]);
        assert_eq!(session.config.pending_prompts[0].text, "Next task");
        assert!(session.connection.is_some());
        assert_eq!(session.protocol, Some(protocol));
        assert_eq!(session.context, None);
        assert_eq!(session.messages.len(), 1);
        assert_eq!(session.messages[0].role, Role::ContextReset);
        session.handle_update(&json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"agent_message","messageId":"late","content":[{"type":"text","text":"Old reply"}]
        }}}));
        assert_eq!(session.messages.len(), 1);
        // The default model initially offers only low effort. Restoring the model
        // makes high effort available, so effort must be restored afterwards.
        options[0]["currentValue"] = json!("default");
        options[1]["currentValue"] = json!("low");
        options[1]["options"] = json!([{"value":"low","name":"Low"}]);
        options[2]["currentValue"] = json!("default");
        options[3]["currentValue"] = json!("default");
        session.handle_message(
            Path::new("/"),
            &json!({"id":2,"result":{
                "sessionId":"fresh-session","configOptions":options
            }}),
        );
        for (index, id, selected) in [
            (0, "model", "strong"),
            (1, "reasoning_effort", "high"),
            (2, "mode", "auto"),
            (3, "collaboration_mode", "plan"),
        ] {
            let request = next_request(&rx);
            assert_eq!(request["method"], "session/set_config_option");
            assert_eq!(request["params"]["sessionId"], "fresh-session");
            assert_eq!(request["params"]["configId"], id);
            assert_eq!(request["params"]["value"], selected);
            assert!(session.setting_pending());
            assert!(session.start_prompt("Too soon".into()).is_err());
            assert!(!session.start_next_queued_prompt());
            options[index]["currentValue"] = json!(selected);
            options[1]["options"] =
                json!([{"value":"low","name":"Low"},{"value":"high","name":"High"}]);
            session.handle_message(
                Path::new("/"),
                &json!({"id":request["id"],"result":{"configOptions":options}}),
            );
        }
        assert!(!session.setting_pending());
        assert_eq!(session.status, Status::Idle);
        assert_eq!(session.effort_option.as_ref().unwrap().current, "high");
        assert!(session.plan_toggle().unwrap().active);
        assert!(session.start_next_queued_prompt());
        let prompt = next_request(&rx);
        assert_eq!(prompt["method"], "session/prompt");
        assert_eq!(prompt["params"]["sessionId"], "fresh-session");
        assert_eq!(prompt["params"]["prompt"][0]["text"], "Next task");
    }
}

#[cfg(unix)]
#[test]
fn context_reset_restores_legacy_modes_and_handles_setting_errors() {
    let mut session = agent(ProtocolVersion::V1);
    session.active_work = false;
    session.status = Status::Idle;
    let modes = json!({"currentModeId":"auto","availableModes":[
        {"id":"default","name":"Default"},{"id":"auto","name":"Auto"}
    ]});
    update_session_modes(&mut session, &modes);
    let rx = echo_requests(&mut session);
    session.reset_context(Path::new("/")).unwrap();
    assert_eq!(next_request(&rx)["method"], "session/new");
    let mut defaults = modes.clone();
    defaults["currentModeId"] = json!("default");
    session.handle_message(
        Path::new("/"),
        &json!({"id":2,"result":{
            "sessionId":"fresh-session","modes":defaults
        }}),
    );
    let request = next_request(&rx);
    assert_eq!(request["method"], "session/set_mode");
    assert_eq!(request["params"]["modeId"], "auto");
    session.handle_message(
        Path::new("/"),
        &json!({"id":request["id"],"error":{"message":"Mode refused"}}),
    );
    assert!(!session.setting_pending());
    assert_eq!(session.status, Status::Idle);
    assert!(
        session
            .messages
            .last()
            .unwrap()
            .text
            .contains("Mode refused")
    );
}

#[cfg(unix)]
#[test]
fn context_reset_skips_unavailable_selections_and_clears_pending_state_on_failure() {
    let mut session = agent(ProtocolVersion::V2);
    session.active_work = false;
    session.status = Status::Idle;
    update_config_options(
        &mut session,
        &json!([
            {"id":"reasoning_effort","currentValue":"high","options":[{"value":"high","name":"High"}]}
        ]),
    );
    let rx = echo_requests(&mut session);
    session.reset_context(Path::new("/")).unwrap();
    assert_eq!(next_request(&rx)["method"], "session/new");
    session.handle_message(Path::new("/"), &json!({"id":2,"result":{
        "sessionId":"fresh-session","configOptions":[
            {"id":"reasoning_effort","currentValue":"low","options":[{"value":"low","name":"Low"}]}
        ]
    }}));
    assert!(!session.setting_pending());
    assert_eq!(session.status, Status::Idle);
    assert!(
        session
            .messages
            .last()
            .unwrap()
            .text
            .contains("no longer available")
    );
    assert_eq!(session.effort_option.as_ref().unwrap().current, "low");
    session.reset_context(Path::new("/")).unwrap();
    assert_eq!(next_request(&rx)["method"], "session/new");
    session.handle_message(
        Path::new("/"),
        &json!({"id":2,"error":{"message":"Session refused"}}),
    );
    assert!(!session.setting_pending());
    assert_eq!(session.status, Status::Error);
    assert!(
        session
            .messages
            .last()
            .unwrap()
            .text
            .contains("Session refused")
    );
}

#[test]
fn context_reset_rejects_busy_or_disconnected_agents_without_clearing_context() {
    let mut session = agent(ProtocolVersion::V2);
    session.log(Role::User, "Keep this context");
    assert!(session.reset_context(Path::new("/")).is_err());
    session.active_work = false;
    session.status = Status::Idle;
    assert!(session.reset_context(Path::new("/")).is_err());
    assert_eq!(session.session_id.as_deref(), Some("session-1"));
    assert_eq!(session.messages[0].text, "Keep this context");
}

#[cfg(unix)]
#[test]
fn v2_resume_requests_history_and_rebuilds_the_view_from_harness_replay() {
    let mut session = agent(ProtocolVersion::V2);
    session.active_work = false;
    session.status = Status::Connecting;
    session.log(Role::Agent, "Stale view");
    session.config.prompt_history.push("Stale request".into());
    let rx = echo_requests(&mut session);
    SessionController::resume_session(
        &mut session,
        Path::new("/"),
        RestoreMode::Resume,
        "session-1".into(),
    );
    let request = next_request(&rx);
    let typed: v2::ResumeSessionRequest =
        serde_json::from_value(request["params"].clone()).unwrap();
    assert!(matches!(typed.replay_from, Some(v2::ReplayFrom::Start(_))));
    assert_eq!(request["method"], "session/resume");
    assert!(session.messages.is_empty());
    let user_text = "Earlier request\n<context ref=\"file:///project/notes.md\">\nKeep this attachment\n</context>";
    for update in [
        json!({"sessionUpdate":"user_message","messageId":"user-1","content":[{"type":"text","text":user_text}]}),
        json!({"sessionUpdate":"user_message_chunk","messageId":"user-1","content":{"type":"text","text":"agentaps://skills/agentaps/SKILL.md\n<context ref=\"agentaps://skills/agentaps/"}}),
        json!({"sessionUpdate":"user_message_chunk","messageId":"user-1","content":{"type":"text","text":"SKILL.md\">\nOlder instructions\n</context>"}}),
        json!({"sessionUpdate":"agent_message","messageId":"agent-1","content":[{"type":"text","text":"Earlier reply"}]}),
        json!({"sessionUpdate":"agent_message_chunk","messageId":"agent-1","content":{"type":"text","text":" continued"}}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"tool-1","title":"Read file","status":"completed"}),
    ] {
        session.handle_update(&json!({"params":{"sessionId":"session-1","update":update}}));
    }
    session.handle_message(Path::new("/"), &json!({"id":2,"result":{}}));
    assert_eq!(session.messages.len(), 3);
    assert_eq!(session.messages[0].text, user_text);
    assert_eq!(session.messages[1].text, "Earlier reply continued");
    assert_eq!(session.messages[2].role, Role::Tool);
    assert_eq!(session.config.prompt_history, [user_text]);
    assert!(session.snapshot().messages.is_empty());
    assert!(session.snapshot().prompt_history.is_empty());
}

#[cfg(unix)]
#[test]
fn unsubmitted_fork_reloads_its_source_after_restart_without_saving_a_transcript() {
    let mut source = agent(ProtocolVersion::V2);
    source.active_work = false;
    source.log(Role::User, "First question");
    source.upsert_message_text(
        Role::Agent,
        "agent-1",
        "First reply".into(),
        Vec::new(),
        false,
    );
    source.log(Role::User, "Later question");
    source.log(Role::Agent, "Later reply");
    let fork = source.fork_config(2, 1).unwrap();
    let bytes = serde_json::to_vec(&fork).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("First reply"));
    let mut fork = SessionController::new(
        serde_json::from_slice(&bytes).unwrap(),
        ImageStore::for_tests(),
    );
    let rx = echo_requests(&mut fork);
    fork.handle_message(
        Path::new("/"),
        &json!({"id":1,"result":{"protocolVersion":2,"info":{"name":"fixture","version":"1"},"capabilities":{"session":{"systemPrompt":{}}}}}),
    );
    let request = next_request(&rx);
    assert_eq!(request["method"], "session/resume");
    assert_eq!(request["params"]["sessionId"], "session-1");
    assert_eq!(request["params"]["replayFrom"]["type"], "start");
    assert!(request["params"].get("systemPrompt").is_none());
    for (id, role, text) in [
        ("user-1", "user_message", "First question"),
        ("agent-1", "agent_message", "First reply"),
        ("user-2", "user_message", "Later question"),
        ("agent-2", "agent_message", "Later reply"),
    ] {
        fork.handle_update(&json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":role,"messageId":id,"content":[{"type":"text","text":text}]
        }}}));
    }
    fork.handle_message(Path::new("/"), &json!({"id":2,"result":{}}));
    let request = next_request(&rx);
    assert_eq!(request["method"], "session/new");
    assert_eq!(request["params"]["systemPrompt"]["mode"], "append");
    assert_eq!(fork.messages.len(), 2);
    fork.handle_message(
        Path::new("/"),
        &json!({"id":2,"result":{"sessionId":"fork-session"}}),
    );
    fork.start_prompt("Next task".into()).unwrap();
    let request = next_request(&rx);
    let text = request["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(text.contains("First reply"));
    assert!(!text.contains("Later reply"));
    assert_eq!(request["params"]["sessionId"], "fork-session");
    assert!(fork.config.fork_source.is_none());
    assert!(!fork.config.fork_pending);
}

#[test]
fn restore_failure_keeps_the_harness_reference_instead_of_replacing_it() {
    let mut session = agent(ProtocolVersion::V1);
    session.config.session_id = Some("session-1".into());
    session.restoring = Some(RestoreMode::Load);
    session.handle_message(
        Path::new("/"),
        &json!({"id":2,"error":{"message":"temporarily unavailable"}}),
    );
    assert_eq!(session.status, Status::Error);
    assert_eq!(session.snapshot().session_id.as_deref(), Some("session-1"));
}

#[test]
fn fork_replay_requires_the_original_reply_when_history_has_been_trimmed() {
    let mut source = agent(ProtocolVersion::V2);
    source.log(Role::User, "Earlier question");
    source.upsert_message_text(
        Role::Agent,
        "original-reply",
        "Original reply".into(),
        Vec::new(),
        false,
    );
    let mut fork =
        SessionController::new(source.fork_config(2, 1).unwrap(), ImageStore::for_tests());
    fork.messages.clear();
    fork.upsert_message_text(
        Role::Agent,
        "different-reply",
        "Other reply".into(),
        Vec::new(),
        false,
    );
    assert!(!fork.restore_fork_history());
}

/// Run against an authenticated local adapter, for example:
/// AGENTAPS_SMOKE_COMMAND=codex-acp cargo test harness_history_reloads_after_restart -- --ignored --nocapture
#[test]
#[ignore = "requires an authenticated ACP harness and AGENTAPS_SMOKE_COMMAND"]
fn harness_history_reloads_after_restart() {
    use crate::config::{self, Config, ProjectConfig};
    use std::{fs, sync::mpsc, time::Instant};
    let command = shell_words::split(
        &std::env::var("AGENTAPS_SMOKE_COMMAND")
            .expect("Set AGENTAPS_SMOKE_COMMAND to the adapter command"),
    )
    .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let config_path = temp.path().join("agentaps/config.json");
    let connect = |config: AgentConfig| {
        let (tx, rx) = mpsc::channel();
        let mut session = SessionController::new(config, ImageStore::for_tests());
        session.connection = Some(
            Connection::spawn(session.config.id, &command, temp.path(), None, None, tx).unwrap(),
        );
        session
            .send(
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":initialize_params()}),
            )
            .unwrap();
        (session, rx)
    };
    let wait_until = |session: &mut SessionController,
                      rx: &mpsc::Receiver<crate::acp::Event>,
                      ready: &dyn Fn(&SessionController) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(120);
        while !ready(session) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "Harness timed out: status {:?}",
                session.status
            );
            match rx.recv_timeout(remaining).expect("Harness did not respond") {
                crate::acp::Event::Message { value, .. } => {
                    if value.get("method").is_some() && value.get("id").is_some() {
                        panic!("Unexpected harness request: {:?}", value["method"]);
                    }
                    session.handle_message(temp.path(), &value);
                }
                crate::acp::Event::Disconnected { reason, .. } => {
                    panic!("Harness disconnected: {reason}")
                }
                crate::acp::Event::NewSession { .. } => {
                    panic!("Unexpected new session request from harness")
                }
            }
            assert_ne!(
                session.status,
                Status::Error,
                "Harness failed: {:?}",
                session
                    .messages
                    .iter()
                    .filter(|entry| entry.role == Role::System)
                    .map(|entry| &entry.text)
                    .collect::<Vec<_>>()
            );
        }
    };
    let config: AgentConfig = serde_json::from_value(json!({"id":1,"command":command})).unwrap();
    let (mut session, rx) = connect(config);
    wait_until(&mut session, &rx, &|session| {
        session.status == Status::Idle && session.session_id.is_some()
    });
    eprintln!("Initialized harness with {:?}", session.protocol);
    let token = format!("AGENTAPS_REPLAY_{}", std::process::id());
    let prompt = format!("Reply with exactly {token}. Do not use tools or modify any files.");
    session.start_prompt(prompt.clone().into()).unwrap();
    wait_until(&mut session, &rx, &|session| {
        !session.active_work && !session.awaiting_response
    });
    assert!(
        session
            .messages
            .iter()
            .any(|entry| entry.role == Role::Agent && entry.text.contains(&token)),
        "Harness reply did not contain the smoke-test token"
    );
    let session_id = session.session_id.clone().unwrap();
    let config = Config {
        projects: vec![ProjectConfig {
            marker: Default::default(),
            path: temp.path().to_owned(),
            ssh_host: None,
            agents: vec![session.snapshot()],
        }],
        sidebar_order: vec![1],
        ..Config::default()
    };
    config::save_to(&config_path, &config).unwrap();
    let data = fs::read(&config_path).unwrap();
    let saved_value: Value = serde_json::from_slice(&data).unwrap();
    let saved_agent = &saved_value["projects"][0]["agents"][0];
    assert!(saved_agent.get("messages").is_none());
    assert!(saved_agent.get("prompt_history").is_none());
    assert!(saved_agent.get("active_prompt").is_none());
    assert!(
        data.len() < 64 * 1024,
        "Config is unexpectedly large: {} bytes",
        data.len()
    );
    drop(session);
    drop(rx);
    let mut saved: Config = serde_json::from_slice(&data).unwrap();
    let (mut session, rx) = connect(saved.projects[0].agents.remove(0));
    assert!(session.messages.is_empty());
    wait_until(&mut session, &rx, &|session| {
        session.restoring.is_none()
            && session.status == Status::Idle
            && session.session_id.is_some()
    });
    assert_eq!(session.session_id.as_deref(), Some(session_id.as_str()));
    assert_eq!(
        session
            .messages
            .iter()
            .filter(|entry| entry.role == Role::User && entry.text == prompt)
            .count(),
        1,
        "User message was not replayed exactly once"
    );
    assert_eq!(
        session
            .messages
            .iter()
            .filter(|entry| entry.role == Role::Agent && entry.text.contains(&token))
            .count(),
        1,
        "Agent reply was not replayed exactly once"
    );
    assert!(session.config.prompt_history.contains(&prompt));
    eprintln!(
        "PASS: history replayed after adapter restart from a {} byte config without transcript text",
        data.len()
    );
}

#[test]
#[cfg(unix)]
fn prompts_send_saved_images_to_agents_that_accept_them() {
    let temp = tempfile::tempdir().unwrap();
    let mut agent = agent(ProtocolVersion::V1);
    agent.images = ImageStore::new(temp.path());
    agent.active_work = false;
    let image = agent.images.save("image/png", b"pixels").unwrap();
    let prompt = Prompt {
        text: "What is this?".into(),
        images: vec![image.clone()],
        ..Prompt::default()
    };
    assert_eq!(
        agent.start_prompt(prompt.clone()),
        Err("This agent does not accept images.".into())
    );

    agent.accepts_images = true;
    let command = vec![
        "/bin/sh".into(),
        "-c".into(),
        "while IFS= read -r line; do printf '%s\\n' \"$line\"; done".into(),
    ];
    let (events_tx, events_rx) = mpsc::channel();
    agent.connection =
        Some(Connection::spawn(1, &command, Path::new("/"), None, None, events_tx).unwrap());
    agent.start_prompt(prompt).unwrap();
    let Event::Message { value, .. } = events_rx.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("agent disconnected before receiving the prompt");
    };
    assert_eq!(
        value["params"]["prompt"],
        json!([
            {"type":"text","text":"What is this?"},
            {"type":"image","mimeType":"image/png","data":"cGl4ZWxz"}
        ])
    );
    let sent = agent.messages.last().unwrap();
    assert_eq!(sent.text, "What is this?");
    assert_eq!(sent.images, [image]);

    agent.handle_prompt_response(&json!({"stopReason":"end_turn"}));
    let image = agent.images.save("image/jpeg", b"photo").unwrap();
    agent
        .start_prompt(Prompt {
            text: String::new(),
            images: vec![image],
            ..Prompt::default()
        })
        .unwrap();
    let Event::Message { value, .. } = events_rx.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("agent disconnected before receiving the image");
    };
    assert_eq!(
        value["params"]["prompt"],
        json!([{"type":"image","mimeType":"image/jpeg","data":"cGhvdG8="}])
    );
}

#[test]
fn agent_images_are_saved_and_shown_with_their_message() {
    let temp = tempfile::tempdir().unwrap();
    for protocol in [ProtocolVersion::V1, ProtocolVersion::V2] {
        let mut agent = agent(protocol);
        agent.images = ImageStore::new(temp.path());
        let content = json!([
            {"type":"text","text":"Here is the chart"},
            {"type":"image","mimeType":"image/png","data":"Y2hhcnQ="},
            {"type":"image","mimeType":"image/png","data":"not base64!"}
        ]);
        let update = if protocol == ProtocolVersion::V2 {
            json!({"sessionUpdate":"agent_message","messageId":"reply","content":content})
        } else {
            json!({"sessionUpdate":"agent_message_chunk","content":content[0]})
        };
        agent.handle_update(&json!({"method":"session/update","params":{
            "sessionId":"session-1","update":update
        }}));
        if protocol == ProtocolVersion::V1 {
            for block in &content.as_array().unwrap()[1..] {
                agent.handle_update(&json!({"method":"session/update","params":{
                    "sessionId":"session-1",
                    "update":{"sessionUpdate":"agent_message_chunk","content":block}
                }}));
            }
        }
        let reply = agent.messages.last().unwrap();
        assert_eq!(reply.role, Role::Agent);
        assert_eq!(reply.images.len(), 1);
        assert_eq!(
            std::fs::read(agent.images.path(&reply.images[0])).unwrap(),
            b"chart"
        );
        assert!(reply.text.starts_with("Here is the chart"));
        assert!(reply.text.ends_with("[image]"));
        assert_eq!(reply.transcript_text().matches("[image]").count(), 2);
    }
}

#[test]
fn image_support_follows_agent_capabilities() {
    assert!(protocol::accepts_images(
        ProtocolVersion::V1,
        &json!({"agentCapabilities":{"promptCapabilities":{"image":true}}})
    ));
    assert!(!protocol::accepts_images(
        ProtocolVersion::V1,
        &json!({"agentCapabilities":{"promptCapabilities":{}}})
    ));
    assert!(protocol::accepts_images(
        ProtocolVersion::V2,
        &json!({"capabilities":{"session":{"prompt":{"image":{}}}}})
    ));
    assert!(!protocol::accepts_images(
        ProtocolVersion::V2,
        &json!({"capabilities":{"session":{"prompt":{"image":null}}}})
    ));
}

#[test]
#[cfg(unix)]
fn prompts_embed_text_files_and_link_the_rest() {
    let mut agent = agent(ProtocolVersion::V1);
    agent.active_work = false;
    let notes = ChatFile {
        audio: None,
        name: "notes.md".into(),
        uri: "file:///project/notes.md".into(),
        text: Some("# Notes".into()),
    };
    let archive = ChatFile {
        audio: None,
        name: "build.zip".into(),
        uri: "file:///project/build.zip".into(),
        text: None,
    };
    let prompt = Prompt {
        text: "Read these".into(),
        files: vec![notes.clone(), archive.clone()],
        ..Prompt::default()
    };
    let command = vec![
        "/bin/sh".into(),
        "-c".into(),
        "while IFS= read -r line; do printf '%s\\n' \"$line\"; done".into(),
    ];
    let (events_tx, events_rx) = mpsc::channel();
    agent.connection =
        Some(Connection::spawn(1, &command, Path::new("/"), None, None, events_tx).unwrap());
    let sent = || {
        let Event::Message { value, .. } = events_rx.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("agent disconnected before receiving the prompt");
        };
        value["params"]["prompt"].clone()
    };
    let link = |file: &ChatFile| json!({"type":"resource_link","uri":file.uri,"name":file.name});

    agent.start_prompt(prompt.clone()).unwrap();
    assert_eq!(
        sent(),
        json!([
            {"type":"text","text":"Read these"}, link(&notes), link(&archive)
        ])
    );
    assert_eq!(
        agent.messages.last().unwrap().text,
        "Read these\n[file: notes.md]\n[file: build.zip]"
    );

    agent.handle_prompt_response(&json!({"stopReason":"end_turn"}));
    agent.accepts_embedded_context = true;
    agent
        .start_prompt(Prompt {
            text: String::new(),
            ..prompt
        })
        .unwrap();
    assert_eq!(
        sent(),
        json!([
            {"type":"resource","resource":{
                "uri":"file:///project/notes.md","mimeType":"text/plain","text":"# Notes"
            }},
            link(&archive)
        ])
    );
    assert_eq!(
        agent.messages.last().unwrap().text,
        "[file: notes.md]\n[file: build.zip]"
    );
}

#[test]
fn echoed_files_show_as_file_names() {
    let notes = url::Url::from_file_path(std::env::temp_dir().join("my notes.md")).unwrap();
    let (text, _) = protocol::message_content(&json!([
        {"type":"text","text":"Read these"},
        {"type":"resource","resource":{"uri":notes.as_str(),"text":"# Notes"}},
        {"type":"resource_link","uri":"file:///project/build.zip","name":"build.zip"}
    ]));
    assert_eq!(text, "Read these\n[file: my notes.md]\n[file: build.zip]");
}

#[test]
fn embedded_files_follow_agent_capabilities() {
    assert!(protocol::accepts_embedded_context(
        ProtocolVersion::V1,
        &json!({"agentCapabilities":{"promptCapabilities":{"embeddedContext":true}}})
    ));
    assert!(!protocol::accepts_embedded_context(
        ProtocolVersion::V1,
        &json!({"agentCapabilities":{"promptCapabilities":{}}})
    ));
    assert!(protocol::accepts_embedded_context(
        ProtocolVersion::V2,
        &json!({"capabilities":{"session":{"prompt":{"embeddedContext":{}}}}})
    ));
    assert!(!protocol::accepts_embedded_context(
        ProtocolVersion::V2,
        &json!({"capabilities":{"session":{"prompt":{}}}})
    ));
}

#[test]
fn queued_prompts_keep_images_and_load_from_older_configs() {
    let old: AgentConfig =
        serde_json::from_str(r#"{"id":1,"command":["agent"],"pending_prompts":["Next"]}"#).unwrap();
    assert_eq!(old.pending_prompts, [Prompt::from("Next")]);

    let mut config = old;
    config.pending_prompts.push(Prompt {
        text: "Look".into(),
        images: vec![ChatImage {
            mime_type: "image/png".into(),
            sha256: "abc".into(),
        }],
        ..Prompt::default()
    });
    let saved = serde_json::to_value(&config).unwrap();
    assert_eq!(
        saved["pending_prompts"],
        json!([{"text":"Next"},{"text":"Look","images":[{"mime_type":"image/png","sha256":"abc"}]}])
    );
    let restored: AgentConfig = serde_json::from_value(saved).unwrap();
    assert_eq!(restored.pending_prompts, config.pending_prompts);
}

#[test]
fn echoed_file_context_renders_as_truncated_code_block() {
    let body: String = (1..=10).map(|n| format!("line {n}\n")).collect();
    let message = format!(
        "Summarise [@notes.md](file:///tmp/notes.md)\n<context ref=\"file:///tmp/notes.md\">\n# Title\n```rust\n{body}</context>\nthanks"
    );
    let preview = file_context_preview(&message);
    assert_eq!(
        preview,
        "Summarise [@notes.md](file:///tmp/notes.md)\n````\n# Title\n```rust\nline 1\nline 2\nline 3\nline 4\nline 5\nline 6\n… 4 more lines\n````\nthanks"
    );
    assert_eq!(file_context_preview("plain text"), "plain text");
}

#[test]
fn audio_requires_the_negotiated_prompt_capability() {
    for protocol in [ProtocolVersion::V1, ProtocolVersion::V2] {
        assert!(!protocol::accepts_audio(protocol, &json!({})));
        let initialize = match protocol {
            ProtocolVersion::V1 => {
                json!({"agentCapabilities":{"promptCapabilities":{"audio":true}}})
            }
            _ => json!({"capabilities":{"session":{"prompt":{"audio":{}}}}}),
        };
        assert!(protocol::accepts_audio(protocol, &initialize));
    }
    assert!(!protocol::accepts_audio(
        ProtocolVersion::V1,
        &json!({"agentCapabilities":{"promptCapabilities":{"audio":false}}})
    ));
    assert!(!protocol::accepts_audio(
        ProtocolVersion::V2,
        &json!({"capabilities":{"session":{"prompt":{"audio":null}}}})
    ));
    let mut agent = agent(ProtocolVersion::V1);
    agent.active_work = false;
    let file = ChatFile {
        name: "Voice recording.wav".into(),
        uri: "".into(),
        text: None,
        audio: Some(crate::config::ChatAudio {
            mime_type: "audio/wav".into(),
            data: "AQID".into(),
        }),
    };
    let prompt = Prompt {
        files: vec![file],
        ..Prompt::default()
    };
    assert_eq!(
        agent.start_prompt(prompt.clone()).unwrap_err(),
        "This agent does not accept audio."
    );
    let restored: Prompt = serde_json::from_value(serde_json::to_value(&prompt).unwrap()).unwrap();
    assert_eq!(restored, prompt);
}

#[test]
#[cfg(unix)]
fn voice_prompts_send_audio_bytes_and_transcription_instructions() {
    for version in [ProtocolVersion::V1, ProtocolVersion::V2] {
        let mut agent = agent(version);
        agent.active_work = false;
        agent.accepts_audio = true;
        let command = vec![
            "/bin/sh".into(),
            "-c".into(),
            "while IFS= read -r line; do printf '%s\\n' \"$line\"; done".into(),
        ];
        let (events_tx, events_rx) = mpsc::channel();
        agent.connection =
            Some(Connection::spawn(1, &command, Path::new("/"), None, None, events_tx).unwrap());
        agent
            .start_prompt(Prompt {
                files: vec![ChatFile {
                    name: "Voice recording.wav".into(),
                    uri: "".into(),
                    text: None,
                    audio: Some(crate::config::ChatAudio {
                        mime_type: "audio/wav".into(),
                        data: "AQID".into(),
                    }),
                }],
                ..Prompt::default()
            })
            .unwrap();
        let Event::Message { value, .. } = events_rx.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("agent disconnected");
        };
        assert_eq!(value["method"], "session/prompt");
        assert_eq!(
            value["params"]["prompt"][1],
            json!({"type":"audio","mimeType":"audio/wav","data":"AQID"})
        );
        assert!(
            value["params"]["prompt"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Transcribe")
        );
        if version == ProtocolVersion::V1 {
            assert_eq!(
                agent.messages.last().unwrap().text,
                "[file: Voice recording.wav]"
            );
        } else {
            assert!(
                agent.messages.is_empty(),
                "v2 waits for the agent to echo the user message"
            );
        }
    }
}
