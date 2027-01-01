use super::*;
use crate::session::test_agent;

#[test]
fn branch_labels_unborn_and_detached_heads_without_git() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("agentaps-branch-{}-{stamp}", std::process::id()));
    let repo = gix::init(&path).unwrap();
    std::fs::write(repo.git_dir().join("HEAD"), "ref: refs/heads/topic\n").unwrap();
    assert_eq!(branch(&path), "topic");

    let id = repo.write_blob(b"detached head fixture").unwrap();
    std::fs::write(repo.git_dir().join("HEAD"), format!("{id}\n")).unwrap();
    let detached = branch(&path);
    assert!(id.to_string().starts_with(&detached));
    assert!(detached.len() < id.to_string().len());

    drop(repo);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn session_search_prefers_direct_name_matches() {
    let direct = session_search_score(
        "agentaps",
        Path::new("/dev/agentaps"),
        "main",
        "Codex",
        None,
    );
    let path_only = session_search_score(
        "agentaps",
        Path::new("/dev/agentaps/examples"),
        "main",
        "Codex",
        None,
    );
    assert!(direct > path_only);
    assert!(
        session_search_score("codex", Path::new("/dev/project"), "main", "Codex", None).is_some()
    );
    assert!(
        session_search_score(
            "login",
            Path::new("/dev/project"),
            "main",
            "Codex",
            Some("Fix login flow")
        )
        .is_some()
    );
    assert_eq!(
        session_search_score("missing", Path::new("/dev/project"), "main", "Codex", None),
        None
    );
}

#[test]
fn workspace_view_keeps_sidebar_selection_exclusive() {
    let first = SessionLocation {
        project_index: 0,
        agent_index: 0,
    };
    let second = SessionLocation {
        project_index: 0,
        agent_index: 1,
    };
    let conversation = WorkspaceView::Conversation(first);
    assert_eq!(conversation.highlighted_session(), Some(first));
    let archive = conversation.toggle_archive();
    assert_eq!(archive.highlighted_session(), None);
    assert_eq!(archive.displayed_session(), Some(first));
    assert_eq!(archive.toggle_archive(), conversation);

    let folders = conversation.open_picker(PickerStep::Folders);
    assert_eq!(folders.highlighted_session(), None);
    assert_eq!(folders.displayed_session(), None);
    assert_eq!(folders.return_to(), Some(first));

    let changing_folder = conversation.open_picker(PickerStep::ChangeFolder { session: first });
    assert_eq!(changing_folder.return_to(), Some(first));
    assert_eq!(changing_folder.displayed_session(), None);
    assert_eq!(
        changing_folder.session_archived(first, Some(second)),
        WorkspaceView::NewSession {
            step: PickerStep::Folders,
            return_to: Some(second),
        }
    );

    let agents = folders.open_picker(PickerStep::Agents { project_index: 0 });
    assert_eq!(agents.highlighted_session(), None);
    assert_eq!(agents.return_to(), Some(first));

    assert_eq!(agents.toggle_archive(), archive);

    let updated = agents.session_archived(first, Some(second));
    assert_eq!(updated.highlighted_session(), None);
    assert_eq!(updated.return_to(), Some(second));
    assert_eq!(
        updated.toggle_archive().toggle_archive(),
        WorkspaceView::Conversation(second)
    );
    assert_eq!(
        conversation.session_archived(first, None),
        WorkspaceView::Empty
    );
}

#[test]
fn sidebar_icons_are_bundled() {
    for icon in ProjectIcon::ALL {
        for open in [true, false] {
            let path = icon.symbol(open).1.path();
            assert!(
                gpui_kit::AssetSource::load(&AppAssets, &path)
                    .unwrap()
                    .is_some(),
                "{path}"
            );
        }
    }
    assert!(
        gpui_kit::AssetSource::load(&AppAssets, "icons/inbox.svg")
            .unwrap()
            .is_some()
    );
    assert!(
        gpui_kit::AssetSource::load(&AppAssets, "icons/undo-2.svg")
            .unwrap()
            .is_some()
    );
    assert!(
        gpui_kit::AssetSource::load(&AppAssets, "icons/mobile.svg")
            .unwrap()
            .is_some()
    );
}

#[test]
fn prompt_recall_walks_history_and_restores_draft() {
    let history = vec!["first".into(), "second\nline".into()];
    let mut recall = None;
    assert_eq!(
        PromptRecall::step(&mut recall, 7, &history, "draft", false),
        None
    );
    assert_eq!(
        PromptRecall::step(&mut recall, 7, &history, "draft", true),
        Some("second\nline".into())
    );
    assert_eq!(
        PromptRecall::step(&mut recall, 7, &history, "second\nline", true),
        Some("first".into())
    );
    assert_eq!(
        PromptRecall::step(&mut recall, 7, &history, "first", true),
        Some("first".into())
    );
    assert_eq!(
        PromptRecall::step(&mut recall, 7, &history, "first", false),
        Some("second\nline".into())
    );
    assert_eq!(
        PromptRecall::step(&mut recall, 7, &history, "second\nline", false),
        Some("draft".into())
    );
    assert_eq!(
        PromptRecall::step(&mut recall, 8, &history, "other draft", true),
        Some("second\nline".into())
    );
    assert_eq!(recall.unwrap().draft, "other draft");
}

#[test]
fn sidebar_drag_moves_in_both_directions() {
    let mut order = vec![1, 2, 3, 4];
    assert!(move_sidebar_id(&mut order, 1, 3));
    assert_eq!(order, vec![2, 3, 1, 4]);
    assert!(move_sidebar_id(&mut order, 4, 2));
    assert_eq!(order, vec![4, 2, 3, 1]);
    assert!(!move_sidebar_id(&mut order, 4, 4));
}

#[test]
fn adjacent_tool_calls_form_one_group() {
    let mut agent = test_agent(ProtocolVersion::V2);
    agent.log(Role::Tool, "first tool");
    agent.log(Role::Tool, "second tool");
    agent.log(Role::Agent, "answer");
    agent.log(Role::Tool, "later tool");
    assert_eq!(tool_run_end(&agent.messages, 0), 2);
    assert_eq!(tool_run_end(&agent.messages, 3), 4);
    agent.config.archived = true;
    assert!(agent.snapshot().archived);
}

#[test]
fn tool_activity_describes_search_read_and_review() {
    assert_eq!(
        tool_description("rg -n 'guardian|review|tool call' src"),
        ("Search guardian|review|tool call in src".into(), true)
    );
    assert_eq!(
        tool_description("/bin/bash -lc \"sed -n '1,80p' src/main.rs\""),
        ("Read src/main.rs".into(), true)
    );
    assert_eq!(
        tool_description("cd /project && head -80 README.md && ls && git log --oneline | wc -l"),
        ("Inspect project (4 steps)".into(), true)
    );
    assert_eq!(
        tool_description("cat src/app.rs && cat src/app/tests.rs && cat src/app/render.rs"),
        ("Read files (3 steps)".into(), true)
    );
    assert_eq!(
        tool_description("cargo fmt --all -- --check && git diff --check"),
        ("Check formatting · Check patch whitespace".into(), true)
    );
    assert_eq!(
        tool_description("cargo test --locked file_mention_completes_at_cursor"),
        ("Run targeted test".into(), true)
    );
    let mut agent = test_agent(ProtocolVersion::V1);
    agent.log(Role::Tool, "rg -n guardian src");
    agent.log(Role::Tool, "Guardian Review");
    agent.log(Role::Tool, "cat README.md");
    assert_eq!(tool_group_heading(&agent.messages), "Activity");
    assert_eq!(markdown_code_block("a ``` b"), "````\na ``` b\n````");
}

#[test]
fn tool_group_heading_tracks_live_and_finished_steps() {
    let mut agent = test_agent(ProtocolVersion::V2);
    agent.log(Role::Tool, "cat src/app.rs · completed");
    agent.log(Role::Tool, "cargo test --locked cursor_test · in_progress");
    agent.log(Role::Tool, "Guardian Review · completed");
    assert_eq!(
        tool_group_heading(&agent.messages),
        "Working · Running targeted test"
    );
    agent.messages[1].text = "cargo test --locked cursor_test · completed".into();
    assert_eq!(tool_group_heading(&agent.messages), "Completed");
    agent.log(Role::Tool, "Using tool · in_progress");
    assert_eq!(tool_group_heading(&agent.messages), "Working · Using tool");
    agent.messages.pop();
    agent.messages[2].text = "Guardian Review · pending".into();
    assert_eq!(tool_group_heading(&agent.messages), "Completed");
    agent.messages[2].text = "Guardian Review · failed".into();
    assert_eq!(tool_group_heading(&agent.messages), "Completed");
}

#[test]
fn file_mention_completes_at_cursor_without_changing_surrounding_text() {
    let draft = "Check 🦀 @src/ma and @other";
    let cursor = Position::new(0, "Check 🦀 @src/ma".encode_utf16().count() as u32);
    let (range, query) = file_mention(draft, cursor).unwrap();
    assert_eq!(query, "src/ma");
    let (completed, position) = completed_file_text(draft, range, "src/main.rs");
    assert_eq!(completed, "Check 🦀 @src/main.rs and @other");
    assert_eq!(
        position.character,
        "Check 🦀 @src/main.rs ".encode_utf16().count() as u32
    );
    assert!(file_mention(&completed, position).is_none());
    let draft = "Review @src/main soon";
    let cursor = Position::new(0, "Review @src/ma".encode_utf16().count() as u32);
    let (range, query) = file_mention(draft, cursor).unwrap();
    assert_eq!(query, "src/ma");
    let (completed, position) = completed_file_text(draft, range, "src/main.rs");
    assert_eq!(completed, "Review @src/main.rs soon");
    assert!(file_mention(&completed, position).is_none());
    let draft = "Review @src/ma";
    let cursor = Position::new(0, draft.encode_utf16().count() as u32);
    let (range, _) = file_mention(draft, cursor).unwrap();
    let (completed, position) = completed_file_text(draft, range, "src/main.rs");
    assert_eq!(completed, "Review @src/main.rs ");
    assert!(file_mention(&completed, position).is_none());
    assert!(file_mention("email@example.com", Position::new(0, 17)).is_none());
}

#[test]
fn slash_commands_follow_agent_snapshots_and_complete_with_input_hint() {
    let mut agent = test_agent(ProtocolVersion::V1);
    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"available_commands_update","availableCommands":[
                {"name":"review","description":"Review changes","input":{"hint":"files"}},
                {"name":"reset","description":"Reset chat"}
            ]
        }}}),
    );
    assert_eq!(
        matching_slash_commands(&agent.config.available_commands, "/re").len(),
        2
    );
    assert_eq!(
        matching_slash_commands(&agent.config.available_commands, "/review ").len(),
        0
    );
    assert_eq!(
        completed_slash_text(&agent.config.available_commands[0]),
        "/review "
    );
    assert_eq!(
        completed_slash_text(&agent.config.available_commands[1]),
        "/reset"
    );

    SessionController::handle_update(
        &mut agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"available_commands_update","availableCommands":[
                {"name":"plan","description":"Plan work"}
            ]
        }}}),
    );
    assert_eq!(
        matching_slash_commands(&agent.config.available_commands, "/re").len(),
        0
    );

    let mut v2_agent = self::test_agent(ProtocolVersion::V2);
    SessionController::handle_update(
        &mut v2_agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"available_commands_update","availableCommands":[
                {"name":"plan","description":"Plan work"}
            ]
        }}}),
    );
    assert_eq!(v2_agent.config.available_commands[0].name, "plan");

    SessionController::handle_update(
        &mut v2_agent,
        &json!({"params":{"sessionId":"session-1","update":{
            "sessionUpdate":"available_commands_update","availableCommands":[
                {"type":"command","name":"review","description":"Review changes","input":{"type":"text","hint":"files"}},
                {"type":"skill","name":"plan-work","description":"Plan work"}
            ]
        }}}),
    );
    assert_eq!(v2_agent.config.available_commands.len(), 1);
    assert_eq!(
        completed_slash_text(&v2_agent.config.available_commands[0]),
        "/review "
    );
}

#[test]
fn submitting_keeps_explicit_newlines() {
    assert_eq!(submitted_prompt("first\nsecond\n"), "first\nsecond");
    assert_eq!(submitted_prompt("first\n\n"), "first\n");
}

#[test]
fn shell_mode_requires_first_character_and_preserves_command_text() {
    assert_eq!(
        shell_command("!  printf 'hello'\n"),
        Some("  printf 'hello'\n")
    );
    assert_eq!(shell_command(" !printf hello"), None);
    assert_eq!(shell_command("! \n"), None);
    assert_eq!(
        shell_command_in_message("!printf hello"),
        Some("printf hello")
    );
    assert_eq!(
        shell_command_in_message(&prompt_for_agent("!printf hello")),
        Some("printf hello")
    );
    assert_eq!(prompt_for_agent("ask ! for help"), "ask ! for help");
    assert_eq!(
        prompt_for_agent("!  printf 'hello'\nnext"),
        "Run this shell command exactly as written, then report its output:\n\n  printf 'hello'\nnext"
    );
}

#[gpui_kit::test]
fn zoom_shortcuts_and_menu_actions_change_the_font_scale(cx: &mut gpui_kit::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    config::save_to(
        &temp.path().join("agentaps/config.json"),
        &Config::default(),
    )
    .unwrap();
    let config_env = if cfg!(windows) {
        "APPDATA"
    } else {
        "XDG_CONFIG_HOME"
    };
    let original_config_home = std::env::var_os(config_env);
    // SAFETY: no other test in this process reads the config directory while this
    // test runs; Workspace::new is only constructed here.
    unsafe { std::env::set_var(config_env, temp.path()) };
    cx.update(|cx| {
        cx.set_app_identity(APP_IDENTIFIER, "Agentaps");
        gpui_kit::init(cx);
        theme::apply(cx);
        cx.bind_keys([
            KeyBinding::new("cmd-=", ZoomIn, None),
            KeyBinding::new("cmd--", ZoomOut, None),
            KeyBinding::new("cmd-0", ZoomReset, None),
        ]);
        cx.bind_keys(key_bindings());
    });
    let (workspace, cx) = cx.add_window_view(Workspace::new);
    // The zoom must land on the theme: in the real app the gpui-component
    // Root plugin resets window.rem_size to theme.font_size before every
    // frame, so theme.font_size is what actually reaches the paint.
    let zoom_state = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| {
            let theme = Theme::global(cx);
            (
                workspace.read(cx).font_scale,
                theme.font_size,
                theme.mono_font_size,
            )
        })
    };

    assert_eq!(
        zoom_state(cx),
        (1.0, px(BASE_FONT_SIZE), px(BASE_MONO_FONT_SIZE))
    );
    let default_max_rows = cx.update(|_, cx| workspace.read(cx).conversation.max_rows);
    cx.simulate_keystrokes("cmd-=");
    assert_eq!(
        zoom_state(cx),
        (1.1, px(BASE_FONT_SIZE * 1.1), px(BASE_MONO_FONT_SIZE * 1.1)),
        "Cmd+= should zoom in"
    );
    cx.update(|_, cx| workspace.update(cx, |this, _| this.persistence.wait().unwrap()));
    let (saved, _) = config::load().expect("zooming should save the config");
    assert_eq!(saved.font_scale, 1.1, "Cmd+= should persist the zoom level");
    assert!(
        cx.update(|_, cx| workspace.read(cx).conversation.max_rows) < default_max_rows,
        "zooming in should reserve more room above a long draft"
    );
    cx.simulate_keystrokes("cmd--");
    assert_eq!(
        zoom_state(cx),
        (1.0, px(BASE_FONT_SIZE), px(BASE_MONO_FONT_SIZE)),
        "Cmd+- should zoom out"
    );
    cx.dispatch_action(ZoomIn);
    assert_eq!(
        zoom_state(cx),
        (1.1, px(BASE_FONT_SIZE * 1.1), px(BASE_MONO_FONT_SIZE * 1.1)),
        "menu-dispatched ZoomIn should zoom in"
    );
    cx.dispatch_action(ZoomReset);
    assert_eq!(
        zoom_state(cx),
        (1.0, px(BASE_FONT_SIZE), px(BASE_MONO_FONT_SIZE)),
        "menu-dispatched ZoomReset should reset"
    );
    cx.update(|_, cx| workspace.update(cx, |this, _| this.persistence.wait().unwrap()));
    let (saved, _) = config::load().expect("zooming should save the config");
    assert_eq!(saved.font_scale, 1.0, "ZoomReset should persist the reset");

    // The acknowledgement notice hides itself after ZOOM_NOTICE_TIMEOUT.
    let notice = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .notice
                .as_ref()
                .map(|notice| notice.message().to_owned())
        })
    };
    cx.dispatch_action(ZoomIn);
    cx.dispatch_action(ZoomIn);
    assert!(cx.update(|_, cx| matches!(workspace.read(cx).notice, Some(Notice::Info(_)))));
    assert_eq!(notice(cx), Some("Zoom 120%".to_string()));
    cx.executor().advance_clock(ZOOM_NOTICE_TIMEOUT);
    cx.run_until_parked();
    assert_eq!(
        notice(cx),
        None,
        "zoom notice should hide after the timeout"
    );

    // A later error or unrelated notice must survive the zoom timer.
    cx.dispatch_action(ZoomIn);
    cx.update(|_, cx| {
        workspace.update(cx, |this, _| {
            this.notice = Some(Notice::Error("Another notice".into()))
        })
    });
    cx.executor().advance_clock(ZOOM_NOTICE_TIMEOUT);
    cx.run_until_parked();
    assert_eq!(notice(cx), Some("Another notice".to_string()));

    // Git results carry their severity into the banner and can be dismissed.
    for (action, result, expected) in [
        (
            crate::git_sync::SyncAction::Pull,
            Ok((0, 0)),
            Notice::Info("Commits pulled.".into()),
        ),
        (
            crate::git_sync::SyncAction::Push,
            Ok((0, 0)),
            Notice::Info("Commits pushed.".into()),
        ),
        (
            crate::git_sync::SyncAction::Pull,
            Err("connection lost".into()),
            Notice::Error("Could not sync commits: connection lost".into()),
        ),
    ] {
        cx.update(|_, cx| {
            workspace.update(cx, |this, cx| {
                this.sync
                    .tx
                    .send(SyncUpdate::OperationFinished {
                        path: temp.path().to_owned(),
                        host: None,
                        action,
                        result,
                        counts: None,
                    })
                    .unwrap();
                this.poll_sync_counts(cx);
                assert_eq!(this.notice, Some(expected));
                this.dismiss_notice(cx);
                assert_eq!(this.notice, None);
            });
        });
    }

    // Theme changes must retain zoom, save the selection, and restore it on launch.
    cx.update(|_, cx| {
        workspace.update(cx, |this, cx| {
            this.select_theme(crate::appearance::Choice::SolarizedLight, cx);
            assert_eq!(
                Theme::global(cx).mode,
                gpui_kit::component::theme::ThemeMode::Light
            );
            assert_eq!(Theme::global(cx).font_size, px(BASE_FONT_SIZE * 1.3));
            assert_eq!(theme::palette(cx).color(BG), Theme::global(cx).background);
        })
    });
    cx.update(|_, cx| workspace.update(cx, |this, _| this.persistence.wait().unwrap()));
    assert_eq!(
        config::load().unwrap().0.theme,
        crate::appearance::Choice::SolarizedLight
    );

    // Finish the previous snapshot before replacing the writer with a failing one.
    cx.update(|_, cx| workspace.update(cx, |this, _| this.persistence.wait().unwrap()));
    let blocked = temp.path().join("blocked");
    std::fs::write(&blocked, "").unwrap();
    cx.update(|_, cx| {
        workspace.update(cx, |this, _| {
            this.persistence =
                crate::persistence::Persistence::at_path(false, Ok(blocked.join("config.json")));
        })
    });
    cx.dispatch_action(ZoomIn);
    cx.update(|_, cx| {
        workspace.update(cx, |this, _| {
            let error = this.persistence.wait().unwrap_err();
            this.notice = Some(Notice::Error(format!("Could not save config: {error}")));
        })
    });
    assert!(notice(cx).unwrap().starts_with("Could not save config:"));
    cx.executor().advance_clock(ZOOM_NOTICE_TIMEOUT);
    cx.run_until_parked();
    assert!(notice(cx).unwrap().starts_with("Could not save config:"));

    // Restore the saved zoom in a fresh workspace after resetting the theme.
    // SAFETY: this test is the only test constructing Workspace in this process.
    unsafe { std::env::set_var(config_env, temp.path()) };
    cx.update(|_, cx| theme::apply(cx));
    let (restored, cx) = cx.add_window_view(Workspace::new);
    cx.update(|_, cx| {
        let restored = restored.read(cx);
        assert_eq!(restored.font_scale, 1.3);
        assert_eq!(
            restored.theme_choice,
            crate::appearance::Choice::SolarizedLight
        );
        assert_eq!(
            Theme::global(cx).mode,
            gpui_kit::component::theme::ThemeMode::Light
        );
        assert_eq!(Theme::global(cx).font_size, px(BASE_FONT_SIZE * 1.3));
        assert_eq!(
            Theme::global(cx).mono_font_size,
            px(BASE_MONO_FONT_SIZE * 1.3)
        );
        assert!(
            restored.conversation.max_rows < default_max_rows,
            "restoring zoom should also limit the composer height"
        );
    });

    // No-op reset must not schedule a timer that removes another notice.
    cx.dispatch_action(ZoomReset);
    cx.executor().advance_clock(ZOOM_NOTICE_TIMEOUT);
    cx.run_until_parked();
    cx.update(|_, cx| {
        restored.update(cx, |this, _| {
            this.notice = Some(Notice::Error("Keep this notice".into()))
        })
    });
    cx.dispatch_action(ZoomReset);
    cx.executor().advance_clock(ZOOM_NOTICE_TIMEOUT);
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| restored
            .read(cx)
            .notice
            .as_ref()
            .map(|notice| notice.message().to_owned())),
        Some("Keep this notice".to_string())
    );
    cx.update(|_, cx| restored.update(cx, |this, _| this.persistence.wait().unwrap()));
    mobile::verify_session_switching_and_mobile_routing(&restored, temp.path(), cx);
    verify_cli_new_session(&restored, temp.path(), cx);
    #[cfg(unix)]
    verify_context_compaction(&restored, temp.path(), cx);
    verify_resets_and_folder_moves_preserve_harness_references(&restored, temp.path(), cx);
    verify_project_session_sidebar(&restored, cx);
    verify_project_agent_picker(&restored, cx);
    verify_inline_session_renaming(&restored, cx);
    verify_workspace_shortcuts(&restored, cx);
    verify_settings_apply_and_persist(&restored, temp.path(), cx);
    verify_key_bindings(&restored, cx);
    verify_notifications_for_background_sessions(&restored, temp.path(), cx);
    verify_streaming_reply_scroll(&restored, temp.path(), cx);
    verify_repository_cloning(&restored, temp.path(), cx);
    verify_split_panes(&restored, temp.path(), cx);
    #[cfg(unix)]
    verify_archiving_releases_and_reconnects_agents(&restored, temp.path(), cx);
    verify_project_archiving(&restored, cx);
    verify_pane_resize_grab_areas(&restored, cx);
    verify_pane_gestures(&restored, cx);
    verify_diff_review(&restored, temp.path(), cx);
    verify_activity_tracking(&restored, cx);
    #[cfg(all(
        feature = "rio-terminal",
        any(target_os = "linux", target_os = "macos")
    ))]
    verify_terminal_pane_menu(&restored, temp.path(), cx);
    verify_auto_advance(&restored, temp.path(), cx);
    verify_pane_link_menu(&restored, cx);
    // SAFETY: restore the process environment modified for this test.
    unsafe {
        if let Some(original) = original_config_home {
            std::env::set_var(config_env, original);
        } else {
            std::env::remove_var(config_env);
        }
    }
}

fn verify_activity_tracking(workspace: &Entity<Workspace>, cx: &mut gpui_kit::VisualTestContext) {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{MouseMoveEvent, WindowVisibility, point};

    let active = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| workspace.read(cx).activity.is_active(Instant::now()))
    };
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(!active(cx), "focus alone must leave activity idle");

    cx.simulate_keystrokes("left");
    assert!(active(cx), "keyboard input must start activity");
    cx.simulate_visibility_change(WindowVisibility::Hidden);
    assert!(!active(cx), "hiding the window must pause activity");

    cx.simulate_visibility_change(WindowVisibility::Visible);
    cx.run_until_parked();
    assert!(!active(cx), "showing the window must leave activity idle");
    cx.simulate_event(MouseMoveEvent {
        position: point(px(30.), px(40.)),
        pressed_button: None,
        modifiers: Default::default(),
    });
    assert!(active(cx), "pointer movement must start activity");
    cx.deactivate_window();
    assert!(!active(cx), "losing focus must pause activity");

    let expected_ms = cx.update(|_, cx| {
        workspace.update(cx, |this, _| {
            this.persist();
            this.persistence.wait().unwrap();
            this.activity.total_ms(Instant::now())
        })
    });
    assert_eq!(config::load().unwrap().0.active_time_ms, expected_ms);

    let original_sidebar = cx.update(|_, cx| {
        let this = workspace.read(cx);
        (this.sidebar_hidden, this.sidebar_fraction)
    });
    for (sidebar_width, show_time) in [(180., false), (320., true)] {
        cx.update(|window, cx| {
            workspace.update(cx, |this, cx| {
                this.sidebar_hidden = false;
                this.sidebar_fraction = sidebar_width / f32::from(window.viewport_size().width);
                cx.notify();
            });
            window.render_frame(cx);
            let clock = window.find("sidebar-activity");
            assert!(clock.visible());
            assert!(clock.bounds().right() <= px(sidebar_width + 1.));
            assert_eq!(
                clock.bounds().size.width > window.rem_size() * 2.,
                show_time
            );
            assert!(window.try_find("workspace-activity").is_none());
        });
    }

    cx.update(|window, cx| {
        window.click("sidebar-activity", cx);
        assert_eq!(
            workspace
                .read(cx)
                .settings
                .as_ref()
                .map(|page| page.section),
            Some(settings::SettingsSection::Activity)
        );
    });

    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.simulate_keystrokes("left");
    assert!(active(cx));
    let click_tracking = |cx: &mut gpui_kit::VisualTestContext| {
        let position = cx.update(|window, cx| {
            window.render_frame(cx);
            let toggle = window.find("activity-tracking");
            assert!(toggle.visible(), "the tracking switch must be visible");
            toggle.bounds().center()
        });
        cx.simulate_click(position, Default::default());
        cx.run_until_parked();
    };
    click_tracking(cx);
    let disabled_ms = cx.update(|_, cx| {
        workspace.update(cx, |this, _| {
            assert!(!this.activity.enabled());
            this.persistence.wait().unwrap();
            this.activity.total_ms(Instant::now())
        })
    });
    let saved = config::load().unwrap().0;
    assert!(!saved.activity_tracking);
    assert_eq!(saved.active_time_ms, disabled_ms);
    assert!(!active(cx));

    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| this.close_settings(window, cx));
    });
    cx.simulate_keystrokes("left");
    assert!(!active(cx));

    cx.update(|window, cx| {
        assert_eq!(
            workspace.read(cx).activity.total_ms(Instant::now()),
            disabled_ms
        );
        window.render_frame(cx);
        let clock = window.find("sidebar-activity");
        assert!(clock.visible());
        assert!(clock.bounds().size.width <= window.rem_size() * 2.);
        let label = clock
            .label()
            .expect("the clock announces its activity stats");
        assert!(label.starts_with("Activity. Active time this launch "));
        assert!(label.contains(" · Total "));
        assert!(label.ends_with(" · Tracking off"));
        window.click("sidebar-activity", cx);
        assert_eq!(
            workspace
                .read(cx)
                .settings
                .as_ref()
                .map(|page| page.section),
            Some(settings::SettingsSection::Activity)
        );
    });
    click_tracking(cx);
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert!(this.activity.enabled());
            this.close_settings(window, cx);
        });
        window.render_frame(cx);
        let clock = window.find("sidebar-activity");
        assert!(clock.bounds().size.width > window.rem_size() * 2.);
        workspace.update(cx, |this, cx| {
            (this.sidebar_hidden, this.sidebar_fraction) = original_sidebar;
            cx.notify();
        });
    });
    assert!(!active(cx), "enabling tracking must wait for fresh input");
    cx.simulate_keystrokes("left");
    assert!(active(cx));
}

fn verify_file_preview(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    use gpui_kit::test::TestWindowExt as _;

    let root = path.join("review");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let contents = (1..=150)
        .map(|row| format!("line {row}\n"))
        .collect::<String>();
    std::fs::write(root.join("src/settings.rs"), contents).unwrap();
    cx.update(|_, cx| {
        workspace.update(cx, |this, cx| {
            let agent = &mut this.projects[0].agents[0];
            agent.log(Role::User, "Check @src/settings.rs:2");
            agent.log(
                Role::Agent,
                "See [the first line](src/settings.rs#L1) and `src/settings.rs:142`.",
            );
            cx.notify();
        });
    });
    for (label, line) in [
        ("@src/settings.rs:2", 2),
        ("the first line", 1),
        ("src/settings.rs:142", 142),
    ] {
        let point = cx.update(|window, cx| {
            window.render_frame(cx);
            gpui_kit::base::test_support::snapshots(window)
                .iter()
                .find(|element| element.label() == Some(label) && element.visible())
                .unwrap_or_else(|| panic!("missing file link {label}"))
                .bounds()
                .center()
        });
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            let preview = workspace.read(cx).file_preview.as_ref().expect("preview");
            let editor = preview.editor().expect("loaded");
            assert_eq!(
                editor.read(cx).selected_value().as_ref(),
                format!("line {line}")
            );
            let visible = editor.read(cx).visible_row_range().unwrap();
            assert!(
                visible.contains(&(line - 1)),
                "line {line} outside {visible:?}"
            );
        });
    }
    let file = root.join("src/settings.rs");
    let editor = cx.update(|window, cx| {
        let editor = workspace
            .read(cx)
            .file_preview
            .as_ref()
            .unwrap()
            .editor()
            .unwrap()
            .clone();
        editor.update(cx, |input, cx| input.focus(window, cx));
        editor
    });
    cx.simulate_input("edited");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    });
    cx.run_until_parked();
    let saved = std::fs::read_to_string(&file).unwrap();
    assert_eq!(saved.lines().nth(141), Some("edited"));
    cx.simulate_input(" again");
    cx.update(|window, cx| {
        window.click("save-file", cx);
    });
    cx.run_until_parked();
    let saved = std::fs::read_to_string(&file).unwrap();
    assert_eq!(saved.lines().nth(141), Some("edited again"));
    let poll = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |this, cx| this.poll_open_file(window, cx));
        });
        cx.run_until_parked();
    };
    let click = |id: &'static str, cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        });
        cx.run_until_parked();
    };
    // A clean reload keeps the cursor on the same line.
    let external = saved.replace("line 4\n", "updated by agent\n");
    std::fs::write(&file, &external).unwrap();
    poll(cx);
    cx.update(|window, cx| {
        assert_eq!(editor.read(cx).value().as_ref(), external);
        editor.update(cx, |input, cx| input.focus(window, cx));
    });
    cx.simulate_input(" draft");
    // A temporary deletion must not clear the editor or stop future checks.
    std::fs::remove_file(&file).unwrap();
    poll(cx);
    cx.update(|_, cx| assert!(editor.read(cx).value().contains("edited again draft")));
    let disk = external.replace("edited again", "new on disk");
    std::fs::write(&file, &disk).unwrap();
    poll(cx);
    click("compare-file", cx);
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        let snapshots = gpui_kit::base::test_support::snapshots(window);
        let line = |text: &str| {
            snapshots
                .iter()
                .find(|element| element.label() == Some(text) && element.visible())
                .unwrap_or_else(|| panic!("missing comparison line {text}"))
                .bounds()
        };
        let left = line("new on disk");
        let right = line("edited again draft");
        assert_eq!(left.top(), right.top());
        assert!(left.left() < right.left());
    });
    click("use-disk", cx);
    cx.update(|_, cx| assert_eq!(editor.read(cx).value().as_ref(), disk));
    std::fs::write(&file, &external).unwrap();
    poll(cx);
    cx.update(|window, cx| editor.update(cx, |input, cx| input.focus(window, cx)));
    cx.simulate_keystrokes("end");
    cx.simulate_input(" locally");
    std::fs::write(&file, &disk).unwrap();
    poll(cx);
    click("compare-file", cx);
    // A second replacement invalidates the displayed comparison.
    std::fs::write(&file, "another update").unwrap();
    poll(cx);
    click("compare-file", cx);
    click("keep-edits", cx);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "another update");
    // A new change after review must still prevent the write.
    std::fs::write(&file, "agent edit").unwrap();
    click("save-file", cx);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "agent edit");
    click("compare-file", cx);
    click("keep-edits", cx);
    click("save-file", cx);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        external.replace("edited again", "edited again locally")
    );
    cx.update(|window, cx| editor.update(cx, |input, cx| input.focus(window, cx)));
    cx.simulate_input(" unsaved");
    // Two changes share the same displayed context. Select just the agent's
    // change and leave our unsaved line intact.
    let remote = std::fs::read_to_string(&file)
        .unwrap()
        .replace("line 140\n", "agent line\n");
    let draft = cx.update(|_, cx| editor.read(cx).value().to_string());
    let merged = draft.replace("line 140\n", "agent line\n");
    std::fs::write(&file, &remote).unwrap();
    poll(cx);
    let select_first = |cx: &mut gpui_kit::VisualTestContext| {
        click("compare-file", cx);
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            window.click(("merge-change", 0usize), cx);
        });
        cx.run_until_parked();
    };
    select_first(cx);
    click("compare-file", cx); // Cancel
    cx.update(|_, cx| assert_eq!(editor.read(cx).value().as_ref(), draft));
    select_first(cx);
    click("apply-merge", cx);
    cx.update(|_, cx| assert_eq!(editor.read(cx).value().as_ref(), merged));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), remote);
    let (undo, redo) = if cfg!(target_os = "macos") {
        ("cmd-z", "cmd-shift-z")
    } else {
        ("ctrl-z", "ctrl-y")
    };
    cx.simulate_keystrokes(undo);
    cx.update(|_, cx| assert_eq!(editor.read(cx).value().as_ref(), draft));
    cx.simulate_keystrokes(redo);
    click("save-file", cx);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), merged);
    cx.update(|window, cx| editor.update(cx, |input, cx| input.focus(window, cx)));
    cx.simulate_input("more");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.open_diff(0, cx);
            this.open_file(
                file_preview::FileTarget::parse("other.rs").unwrap(),
                window,
                cx,
            );
            this.clear_clean_file();
            assert_eq!(this.file_preview.as_ref().unwrap().editor(), Some(&editor));
            this.notice = None;
        });
        window.click("close-file-preview", cx);
    });
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    cx.update(|window, cx| {
        assert!(editor.read(cx).value().contains("edited again locally"));
        window.click("close-file-preview", cx);
    });
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        let this = workspace.read(cx);
        assert!(this.file_preview.is_none());
        assert!(window.find("diff-body").visible());
        assert_eq!(
            this.diff.comments[&901][0].input.read(cx).value().as_ref(),
            "Restore the previous default."
        );
    });
}

fn verify_diff_review(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    use crate::diff_view::{Hunk, Line, Mark, Side};
    use gpui_kit::component::diff::{DiffLineRange, DiffSide};
    use gpui_kit::test::TestWindowExt as _;

    let first = SessionLocation {
        project_index: 0,
        agent_index: 0,
    };
    let other = SessionLocation {
        agent_index: 1,
        ..first
    };
    let file = "src/settings.rs";
    let load_diff = |this: &mut Workspace, cx: &mut Context<Workspace>| {
        this.diff.set_source_files(vec![DiffFile {
            path: file.into(),
            hunks: vec![Hunk {
                header: "@@ -10,1 +11,50 @@".into(),
                lines: vec![
                    Line {
                        old: Some(Side {
                            number: 10,
                            text: "before".into(),
                            mark: Mark::Removed,
                        }),
                        new: Some(Side {
                            number: 11,
                            text: "after".into(),
                            mark: Mark::Added,
                        }),
                    },
                    Line {
                        old: None,
                        new: Some(Side {
                            number: 12,
                            text: "also added".into(),
                            mark: Mark::Added,
                        }),
                    },
                ]
                .into_iter()
                .chain((13..61).map(|number| Line {
                    old: None,
                    new: Some(Side {
                        number,
                        text: format!("Added line {number}"),
                        mark: Mark::Added,
                    }),
                }))
                .collect(),
            }],
            note: None,
        }]);
        let documents = crate::diff_view::component_files(&this.diff.files).unwrap();
        this.diff
            .viewer
            .update(cx, |state, cx| state.set_files(documents, cx));
    };
    cx.simulate_resize(size(px(1200.), px(900.)));
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.deferred_connections.clear();
            this.projects = vec![ProjectView {
                marker: Default::default(),
                path: path.join("review"),
                ssh_host: None,
                branch: "main".into(),
                sync_counts: None,
                agents: [901, 902]
                    .into_iter()
                    .map(|id| {
                        let mut agent = test_agent(ProtocolVersion::V2);
                        agent.config.id = id;
                        agent.config.command.clear();
                        agent.status = Status::Error;
                        AgentView {
                            controller: agent,
                            elicitations: Vec::new(),
                        }
                    })
                    .collect(),
            }];
            this.set_view(WorkspaceView::Conversation(first), window, cx);
            this.sidebar_hidden = true;
            this.diff.visible = true;
            this.diff.error = None;
            this.set_diff_presentation(DiffPresentation::Split, cx);
            load_diff(this, cx);
            this.conversation.composer.update(cx, |input, cx| {
                input.set_value("Unrelated conversation draft", window, cx);
                input.focus(window, cx);
            });
        });
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        let focused = window.focused(cx);
        let viewport = window.find("diff-body").bounds().size;
        assert!(window.find("send-diff-comments").visible());
        let source_top = window.within(("old", 0usize)).find("source").bounds().top();
        window.within(("old", 0usize)).hover("source", cx);
        window
            .within(("old", 0usize))
            .click(("add-annotation", 0usize), cx);
        assert_eq!(
            window.find("diff-body").bounds().size,
            viewport,
            "adding the first comment preserves the diff viewport",
        );
        assert_eq!(
            window.focused(cx),
            focused,
            "adding a comment preserves focus"
        );
        assert_eq!(
            window.within(("old", 0usize)).find("source").bounds().top(),
            source_top,
            "adding a comment preserves the scroll position",
        );
        let input = workspace.read(cx).diff.comments[&901][0].input.entity_id();
        window.click(("input", input), cx);
    });
    cx.simulate_input("Restore the previous default.");
    verify_file_preview(workspace, path, cx);
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.set_diff_presentation(DiffPresentation::Unified, cx);
            this.diff.viewer.update(cx, |state, cx| {
                state.set_selected_lines(
                    Some(DiffLineRange::new(file, DiffSide::Modified, 11, 12)),
                    cx,
                );
            });
        });
        window.render_frame(cx);
        window
            .within(("new", 1usize))
            .click(("add-annotation", 1usize), cx);
        let input = workspace.read(cx).diff.comments[&901][1].input.entity_id();
        window.click(("input", input), cx);
    });
    cx.simulate_input("Keep these settings together.");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("Check the fallback too.");
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click("send-diff-comments", cx);
        workspace.update(cx, |this, cx| {
            assert!(this.projects[0].agents[0].config.pending_prompts.is_empty());
            assert_eq!(this.diff.comments[&901].len(), 2);
            assert_eq!(this.notice, Some(Notice::Error("Agent is not connected".into())));
            this.set_view(WorkspaceView::Conversation(other), window, cx);
            this.send_diff_comments(901, cx);
            assert!(this.projects[0].agents[1].config.pending_prompts.is_empty());
            this.set_view(WorkspaceView::Conversation(first), window, cx);
            this.projects[0].agents[0].status = Status::Connecting;
            this.diff.set_source_files(Vec::new());
            cx.notify();
        });
        window.render_frame(cx);
        window.click("send-diff-comments", cx);
        workspace.update(cx, |this, cx| {
            let prompts = &this.projects[0].agents[0].config.pending_prompts;
            assert_eq!(prompts.len(), 1);
            assert!(prompts[0].text.contains("src/settings.rs:10 (HEAD)\n  Reviewed start line was \"before\"\n  Restore the previous default."));
            assert!(prompts[0].text.contains("src/settings.rs:11-12 (checkout)"));
            assert!(prompts[0].text.contains("Keep these settings together.\n  Check the fallback too."));
            assert!(!this.diff.comments.contains_key(&901));
            assert_eq!(this.conversation.composer.read(cx).value().as_ref(), "Unrelated conversation draft");
        });
    });
}

#[test]
fn v1_tool_updates_replace_the_same_call_and_keep_approval_status() {
    let mut review_agent = test_agent(ProtocolVersion::V1);
    for update in [
        json!({"sessionUpdate":"tool_call","toolCallId":"guardian-1",
            "title":"Guardian Review","status":"in_progress"}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"guardian-1",
            "status":"completed"}),
    ] {
        SessionController::handle_update(
            &mut review_agent,
            &json!({"params":{"sessionId":"session-1","update":update}}),
        );
    }
    assert_eq!(review_agent.messages.len(), 1);
    assert_eq!(review_agent.messages[0].text, "Guardian Review · completed");
    assert_eq!(tool_group_heading(&review_agent.messages), "Activity");
    let mut tool = test_agent(ProtocolVersion::V2);
    tool.upsert_tool_call(
        &json!({"toolCallId":"command-1","title":"cat README.md","status":"in_progress"}),
    );
    tool.messages[0].text.push_str("\noutput text");
    tool.upsert_tool_call(&json!({"toolCallId":"command-1","status":"completed"}));
    assert_eq!(
        tool.messages[0].text,
        "cat README.md · completed\noutput text"
    );
}

fn verify_cli_new_session(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    use gpui_kit::test::TestWindowExt as _;

    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let command = if cfg!(windows) {
                vec!["cmd".into(), "/c".into(), "pause > nul".into()]
            } else {
                vec!["/bin/sh".into(), "-c".into(), "cat > /dev/null".into()]
            };
            let mut source = test_agent(ProtocolVersion::V2);
            source.config.session_id = Some("session-1".into());
            source.config.command = command.clone();
            source.config.display_name = Some("Calling agent".into());
            source.config.custom_title = Some("Pane alpha".into());
            source.connection = Some(
                Connection::spawn(1, &command, path, None, None, this.events_tx.clone()).unwrap(),
            );
            let connection_id = source.connection.as_ref().unwrap().id;
            this.projects = vec![ProjectView {
                marker: Default::default(),
                path: path.to_owned(),
                ssh_host: None,
                branch: "main".into(),
                sync_counts: None,
                agents: vec![AgentView {
                    controller: source,
                    elicitations: Vec::new(),
                }],
            }];
            this.next_agent_id = 200;
            this.sidebar_order = vec![1];
            this.deferred_connections.clear();
            this.set_view(
                WorkspaceView::NewSession {
                    step: PickerStep::Folders,
                    return_to: None,
                },
                window,
                cx,
            );
            let (reply, result) = mpsc::channel();
            this.events_tx
                .send(Event::NewSession {
                    agent_id: 1,
                    connection_id,
                    open: true,
                    reply,
                })
                .unwrap();
            this.poll_events(window, cx);
            assert_eq!(result.try_recv().unwrap(), Ok(200));
            assert_eq!(this.projects[0].agents.len(), 2);
            let created = &this.projects[0].agents[1].config;
            assert_eq!(created.command, command);
            assert_eq!(created.display_name.as_deref(), Some("Calling agent"));
            assert_eq!(created.session_id, None);
            assert_eq!(
                this.projects[0].agents[0].config.session_id.as_deref(),
                Some("session-1")
            );
            assert_eq!(
                this.view.displayed_session(),
                Some(SessionLocation {
                    project_index: 0,
                    agent_index: 1,
                })
            );

            let (reply, result) = mpsc::channel();
            this.events_tx
                .send(Event::NewSession {
                    agent_id: 1,
                    connection_id: connection_id + 1000,
                    open: true,
                    reply,
                })
                .unwrap();
            this.poll_events(window, cx);
            assert!(result.try_recv().is_err());
            assert_eq!(this.projects[0].agents.len(), 2);

            this.projects[0].agents[1].config.custom_title = Some("Pane bravo".into());
            this.show_session(
                SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                },
                window,
                cx,
            );
            this.sidebar_hidden = true;
            this.close_diff();
        });
    });

    let original_size = cx.update(|window, _| window.viewport_size());
    cx.simulate_resize(size(px(1200.), px(900.)));
    let primary = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    cx.simulate_keystrokes(&format!("{primary}-k"));
    cx.simulate_input("pane");
    cx.simulate_keystrokes("down");
    let origin = cx.update(|_, cx| {
        let this = workspace.read(cx);
        assert_eq!(this.pane_layout.root.panes(), [(this.pane_id, Some(1))]);
        assert_eq!(this.sidebar_search_origin, Some(this.pane_id));
        assert_eq!(this.highlighted_sidebar_result(cx).unwrap().agent_index, 1);
        this.pane_id
    });
    cx.simulate_keystrokes("alt-enter");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let new_pane = this.pane_id;
            let layout = this.pane_layout.clone();
            assert_eq!(
                layout.root.panes(),
                [(origin, Some(1)), (new_pane, Some(200))]
            );
            assert_ne!(new_pane, origin);
            let composer = this.conversation.composer.clone();
            composer.update(cx, |input, cx| {
                input.set_value("Draft in the right pane", window, cx)
            });
            assert!(composer.read(cx).focus_handle(cx).is_focused(window));

            let (reply, result) = mpsc::channel();
            let connection_id = this.projects[0].agents[0].connection.as_ref().unwrap().id;
            this.events_tx
                .send(Event::NewSession {
                    agent_id: 1,
                    connection_id,
                    open: false,
                    reply,
                })
                .unwrap();
            this.poll_events(window, cx);

            assert_eq!(result.try_recv().unwrap(), Ok(201));
            assert_eq!(this.sidebar_order, [1, 200, 201]);
            assert_eq!(
                this.projects[0].agents[2].config.command,
                this.projects[0].agents[0].config.command
            );
            assert_eq!(this.pane_layout, layout);
            assert_eq!(this.pane_id, new_pane);
            assert!(composer.read(cx).focus_handle(cx).is_focused(window));
            assert_eq!(
                composer.read(cx).value().as_ref(),
                "Draft in the right pane"
            );
        });
    });
    cx.simulate_keystrokes(&format!("{primary}-k up enter"));
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(this.pane_id, origin);
            assert_eq!(this.pane_layout.root.panes().len(), 2);
            let right = this.pane_layout.root.panes()[1].0;
            this.activate_pane(right, cx);
            this.close_pane(window, cx);
            this.sidebar_search
                .update(cx, |input, cx| input.set_value("", window, cx));
        });
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.right_click(("agent-title", 200u64), cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("popup-menu").focused(), Some(true));
    });
    cx.simulate_keystrokes("down enter");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(
                this.pane_layout.root.panes(),
                [(origin, Some(1)), (this.pane_id, Some(200))]
            );
            this.close_pane(window, cx);
        });
    });
    cx.simulate_resize(original_size);
}

#[cfg(unix)]
fn verify_context_compaction(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    use gpui_kit::test::TestWindowExt as _;

    let (events_tx, events_rx) = mpsc::channel();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let mut agent = test_agent(ProtocolVersion::V2);
            agent.config.id = 711;
            agent.status = Status::Idle;
            agent.active_work = false;
            agent.config.available_commands = vec![SlashCommand {
                name: "compact".into(),
                description: "Summarize the conversation".into(),
                input: None,
            }];
            agent.connection =
                Some(Connection::spawn(711, &["cat".into()], path, None, None, events_tx).unwrap());
            this.projects = vec![ProjectView {
                marker: Default::default(),
                path: path.to_owned(),
                ssh_host: None,
                branch: "main".into(),
                sync_counts: None,
                agents: vec![AgentView {
                    controller: agent,
                    elicitations: Vec::new(),
                }],
            }];
            this.deferred_connections.clear();
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                }),
                window,
                cx,
            );
            this.conversation
                .composer
                .update(cx, |input, cx| input.set_value("Unsent draft", window, cx));
        });
        window.render_frame(cx);
        window.click("context-711", cx);
        let mut menu = window.within("popup-menu");
        assert_eq!(menu.find(1usize).label(), Some("Compact context"));
        menu.click(1usize, cx);
        let this = workspace.read(cx);
        assert_eq!(this.conversation.composer.read(cx).value(), "Unsent draft");
        assert!(this.projects[0].agents[0].active_work);
    });
    let Event::Message { value, .. } = events_rx.recv_timeout(Duration::from_secs(3)).unwrap()
    else {
        panic!("expected a compaction request");
    };
    assert_eq!(value["method"], "session/prompt");
    assert_eq!(value["params"]["sessionId"], "session-1");
    assert_eq!(value["params"]["prompt"][0]["text"], "/compact");
}

fn verify_resets_and_folder_moves_preserve_harness_references(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let mut original = test_agent(ProtocolVersion::V2);
            original.config.command.clear(); // The folder move should not launch another harness.
            original.active_work = false;
            original.status = Status::Idle;
            let command = if cfg!(windows) {
                vec![
                    "powershell".into(),
                    "-NoProfile".into(),
                    "-Command".into(),
                    "$input | ForEach-Object { $_ }".into(),
                ]
            } else {
                vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    "while IFS= read -r request; do printf '%s\\n' \"$request\"; done".into(),
                ]
            };
            let (events_tx, _events_rx) = mpsc::channel();
            original.connection =
                Some(Connection::spawn(1, &command, path, None, None, events_tx).unwrap());
            original.config.title = Some("Previous task".into());
            original.config.custom_title = Some("Previous session name".into());
            original.log(Role::User, "Previous conversation");
            this.projects = vec![ProjectView {
                marker: Default::default(),
                path: path.to_owned(),
                ssh_host: None,
                branch: "main".into(),
                sync_counts: None,
                agents: vec![AgentView {
                    controller: original,
                    elicitations: Vec::new(),
                }],
            }];
            this.next_agent_id = 200;
            this.sidebar_order = vec![1];
            this.deferred_connections.clear();
            this.reset_context(0, 0, cx);
            assert_eq!(this.projects[0].agents.len(), 2);
            assert_eq!(this.projects[0].agents[0].config.id, 1);
            assert_eq!(this.sidebar_order, [1]);
            assert_eq!(this.projects[0].agents[0].config.session_title(), None);
            assert!(this.projects[0].agents[0].connection.is_some());
            assert_eq!(this.projects[0].agents[1].config.id, 200);
            let archived = &this.projects[0].agents[1];
            assert!(archived.config.archived);
            assert_eq!(archived.config.title.as_deref(), Some("Previous task"));
            assert_eq!(
                archived.config.session_title(),
                Some("Previous session name")
            );
            assert_eq!(archived.config.session_id.as_deref(), Some("session-1"));
            assert!(archived.messages.is_empty());
            assert!(
                this.projects[0].agents[0]
                    .messages
                    .iter()
                    .all(|entry| entry.role != Role::User)
            );
            this.projects[0].agents[0].controller.session_id = Some("reset-session".into());
            this.projects[0].agents[0].config.session_has_activity = true;
            this.projects.push(ProjectView {
                marker: Default::default(),
                path: path.join("other"),
                ssh_host: None,
                branch: "main".into(),
                sync_counts: None,
                agents: Vec::new(),
            });
            this.move_session_to_project(
                SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                },
                1,
                window,
                cx,
            );
            assert!(this.projects[0].agents[0].config.archived);
            assert_eq!(
                this.projects[0].agents[0].config.session_id.as_deref(),
                Some("reset-session")
            );
            assert_eq!(this.projects[1].agents.len(), 1);
            assert!(!this.projects[1].agents[0].config.archived);
            this.persistence.wait().unwrap();
            let (saved, _) = config::load().unwrap();
            assert_eq!(
                saved.projects[0].agents[0].session_id.as_deref(),
                Some("reset-session")
            );
            assert_eq!(
                saved.projects[0].agents[1].session_id.as_deref(),
                Some("session-1")
            );
            assert!(
                saved
                    .projects
                    .iter()
                    .flat_map(|project| &project.agents)
                    .all(|agent| agent.messages.is_empty())
            );
            this.projects.clear();
            this.view = WorkspaceView::Empty;
            this.persistence.dirty = false;
        })
    });
}

fn verify_workspace_shortcuts(workspace: &Entity<Workspace>, cx: &mut gpui_kit::VisualTestContext) {
    let primary = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    let displayed = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| {
            let this = workspace.read(cx);
            this.view.displayed_session().map(|session| {
                this.projects[session.project_index].agents[session.agent_index]
                    .config
                    .id
            })
        })
    };
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let agents = [401, 402, 403, 404].map(|id| {
                let mut agent = test_agent(ProtocolVersion::V2);
                agent.config.id = id;
                agent.config.command.clear();
                agent.config.archived = id == 404;
                AgentView {
                    controller: agent,
                    elicitations: Vec::new(),
                }
            });
            this.projects = vec![ProjectView {
                marker: Default::default(),
                path: PathBuf::from("."),
                ssh_host: None,
                branch: String::new(),
                sync_counts: None,
                agents: agents.into(),
            }];
            this.sidebar_order = vec![403, 401, 404, 402];
            this.sidebar_hidden = false;
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                }),
                window,
                cx,
            );
            this.conversation
                .composer
                .update(cx, |input, cx| input.focus(window, cx));
        });
    });

    // Session cycling follows sidebar order, skips archived sessions, and wraps.
    cx.dispatch_action(NextSession);
    assert_eq!(displayed(cx), Some(402));
    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(
        displayed(cx),
        Some(403),
        "Ctrl+Tab should wrap to the first session"
    );
    cx.dispatch_action(PreviousSession);
    assert_eq!(displayed(cx), Some(402));

    // Numbered shortcuts pick sidebar positions and ignore positions past the end.
    cx.simulate_keystrokes(&format!("{primary}-1"));
    assert_eq!(displayed(cx), Some(403));
    cx.simulate_keystrokes(&format!("{primary}-2"));
    assert_eq!(displayed(cx), Some(401));
    cx.simulate_keystrokes(&format!("{primary}-9"));
    assert_eq!(displayed(cx), Some(401));
    cx.simulate_keystrokes(&format!("{primary}-3"));
    assert_eq!(displayed(cx), Some(402));
    cx.simulate_keystrokes(&format!("{primary}-5"));
    assert_eq!(
        displayed(cx),
        Some(402),
        "missing positions should be ignored"
    );

    // The sidebar shortcut works from the focused composer and persists.
    cx.simulate_keystrokes(&format!("{primary}-b"));
    assert!(cx.update(|_, cx| workspace.read(cx).sidebar_hidden));
    cx.update(|_, cx| workspace.update(cx, |this, _| this.persistence.wait().unwrap()));
    assert!(config::load().unwrap().0.sidebar_hidden);
    cx.dispatch_action(SearchSessions);
    cx.update(|window, cx| {
        let this = workspace.read(cx);
        assert!(!this.sidebar_hidden, "searching should reveal the sidebar");
        assert!(
            this.sidebar_search
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });

    // New Session repeats the displayed session's agent in the same project.
    cx.simulate_keystrokes("ctrl-t");
    cx.update(|_, cx| {
        let this = workspace.read(cx);
        assert_eq!(this.projects[0].agents.len(), 5);
        assert_eq!(
            this.view.displayed_session(),
            Some(SessionLocation {
                project_index: 0,
                agent_index: 4,
            })
        );
    });
    cx.simulate_keystrokes("ctrl-w");
    assert_eq!(displayed(cx), Some(403));
    cx.update(|_, cx| {
        workspace.update(cx, |this, _| {
            assert!(this.projects[0].agents[4].config.archived);
            assert!(!this.projects[0].agents[0].config.archived);
            this.persistence.wait().unwrap();
        });
    });
    assert!(config::load().unwrap().0.projects[0].agents[4].archived);
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.set_view(WorkspaceView::Empty, window, cx)
        })
    });
    cx.simulate_keystrokes(&format!("{primary}-shift-n"));
    assert!(cx.update(|_, cx| matches!(
        workspace.read(cx).view,
        WorkspaceView::NewSession {
            step: PickerStep::Folders,
            ..
        }
    )));
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.set_view(WorkspaceView::Empty, window, cx)
        })
    });
    cx.simulate_keystrokes(&format!("{primary}-n"));
    assert!(cx.update(|_, cx| matches!(
        workspace.read(cx).view,
        WorkspaceView::NewSession {
            step: PickerStep::Folders,
            ..
        }
    )));

    cx.dispatch_action(OpenSettings);
    assert!(cx.update(|_, cx| workspace.read(cx).settings.is_some()));
    cx.dispatch_action(NextSession);
    cx.update(|_, cx| {
        let this = workspace.read(cx);
        assert!(
            this.settings.is_none(),
            "switching sessions should leave settings"
        );
        assert!(this.view.displayed_session().is_some());
    });
}

fn verify_inline_session_renaming(
    workspace: &Entity<Workspace>,
    cx: &mut gpui_kit::VisualTestContext,
) {
    let agent_id = 301;
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let mut agent = test_agent(ProtocolVersion::V2);
            agent.config.id = agent_id;
            agent.config.command.clear();
            this.projects = vec![ProjectView {
                marker: Default::default(),
                path: PathBuf::from("."),
                ssh_host: None,
                branch: String::new(),
                sync_counts: None,
                agents: vec![AgentView {
                    controller: agent,
                    elicitations: Vec::new(),
                }],
            }];
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                }),
                window,
                cx,
            );
        });
    });
    for (draft, save) in [("Inline name", true), ("Discard this", false)] {
        cx.update(|window, cx| {
            workspace.update(cx, |this, cx| {
                this.open_rename_session(agent_id, window, cx);
                let input = this.conversation.renaming.as_ref().unwrap().input.clone();
                input.update(cx, |input, cx| input.set_value(draft, window, cx));
            });
        });
        cx.run_until_parked();
        if save {
            cx.dispatch_action(Enter {
                secondary: false,
                shift: false,
            });
        } else {
            cx.dispatch_action(Escape);
        }
        cx.run_until_parked();
        cx.update(|_, cx| {
            workspace.update(cx, |this, _| {
                assert!(
                    this.conversation.renaming.is_none(),
                    "editor remained open: save={save}"
                );
                assert_eq!(
                    this.agent_mut(agent_id).unwrap().0.config.session_title(),
                    Some("Inline name")
                );
            });
        });
    }
}

fn verify_key_bindings(workspace: &Entity<Workspace>, cx: &mut gpui_kit::VisualTestContext) {
    let record = |shortcut, cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |this, cx| {
                if this.settings.is_none() {
                    this.open_settings(window, cx);
                }
                let page = this.settings.as_mut().unwrap();
                page.section = settings::SettingsSection::KeyBindings;
                page.recording = Some(shortcut);
                page.binding_error = None;
                window.focus(&page.focus, cx);
                cx.notify();
            })
        });
    };
    record(Shortcut::ZoomIn, cx);
    let scale = cx.update(|_, cx| workspace.read(cx).font_scale);
    cx.simulate_keystrokes("secondary-shift-n");
    cx.update(|_, cx| {
        let this = workspace.read(cx);
        assert_eq!(
            this.settings.as_ref().unwrap().recording,
            Some(Shortcut::ZoomIn)
        );
        assert!(this.settings.as_ref().unwrap().binding_error.is_some());
        assert_eq!(this.font_scale, scale);
    });
    cx.simulate_keystrokes("f6");
    cx.update(|_, cx| {
        let this = workspace.read(cx);
        assert_eq!(this.settings.as_ref().unwrap().recording, None);
        assert_eq!(
            this.font_scale, scale,
            "recording must not execute the shortcut"
        );
    });
    cx.simulate_keystrokes("f6");
    assert_eq!(
        cx.update(|_, cx| workspace.read(cx).font_scale),
        scale + FONT_SCALE_STEP
    );
    cx.simulate_keystrokes("secondary-=");
    assert_eq!(
        cx.update(|_, cx| workspace.read(cx).font_scale),
        scale + FONT_SCALE_STEP,
        "the previous binding must stop executing"
    );
    record(Shortcut::Send, cx);
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(!workspace.read(cx).shortcut_customized(Shortcut::Send)));
    record(Shortcut::Send, cx);
    cx.simulate_keystrokes("f7");
    record(Shortcut::Newline, cx);
    cx.simulate_keystrokes("f8");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.persistence.wait().unwrap();
            let (saved, _) = config::load().unwrap();
            assert_eq!(saved.key_bindings, this.key_bindings);
            assert_eq!(
                key_bindings::validated(saved.key_bindings, saved.send_key),
                this.key_bindings
            );
            this.close_settings(window, cx);
            this.projects[0].agents[0].status = Status::Connecting;
            this.projects[0].agents[0].config.pending_prompts.clear();
            this.conversation.composer.update(cx, |input, cx| {
                input.set_value("custom", window, cx);
                input.set_cursor_position(Position::new(0, 6), window, cx);
                input.focus(window, cx);
            });
        })
    });
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| {
        let this = workspace.read(cx);
        assert!(this.projects[0].agents[0].config.pending_prompts.is_empty());
        assert_eq!(
            this.conversation.composer.read(cx).value().as_ref(),
            "custom"
        );
    });
    cx.simulate_keystrokes("f8");
    cx.update(|_, cx| {
        assert_eq!(
            workspace
                .read(cx)
                .conversation
                .composer
                .read(cx)
                .value()
                .as_ref(),
            "custom\n"
        )
    });
    cx.simulate_keystrokes("f7");
    cx.update(|_, cx| {
        let this = workspace.read(cx);
        assert_eq!(
            this.projects[0].agents[0].config.pending_prompts,
            [Prompt::from("custom")]
        );
    });
    record(Shortcut::Confirm, cx);
    cx.simulate_keystrokes("f9");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.close_settings(window, cx);
            this.open_picker(PickerStep::Folders, window, cx);
            this.picker.folder_search = FolderSearch::new(vec![]);
            this.notice = None;
        })
    });
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| assert!(workspace.read(cx).notice.is_none()));
    cx.simulate_keystrokes("f9");
    cx.update(|_, cx| assert!(workspace.read(cx).notice.is_some()));
    record(Shortcut::Dismiss, cx);
    cx.simulate_keystrokes("f10");
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(workspace.read(cx).settings.is_some()));
    cx.simulate_keystrokes("f10");
    cx.update(|_, cx| assert!(workspace.read(cx).settings.is_none()));
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.back_from_picker(window, cx);
            this.reset_settings(window, cx);
            assert!(this.key_bindings.is_empty());
            assert!(this.composer_submits_on_enter());
            this.notice = None;
        })
    });
}

fn verify_settings_apply_and_persist(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    let pending = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| {
            workspace.read(cx).projects[0].agents[0]
                .config
                .pending_prompts
                .clone()
        })
    };
    let draft = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .conversation
                .composer
                .read(cx)
                .value()
                .to_string()
        })
    };
    let type_draft = |text: &str, cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |this, cx| {
                this.conversation.composer.update(cx, |input, cx| {
                    input.set_value(text, window, cx);
                    input.set_cursor_position(Position::new(0, text.len() as u32), window, cx);
                    input.focus(window, cx);
                });
            })
        });
    };
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let mut agent = test_agent(ProtocolVersion::V2);
            agent.config.command.clear();
            agent.status = Status::Connecting;
            this.projects = vec![ProjectView {
                marker: Default::default(),
                path: path.to_owned(),
                ssh_host: None,
                branch: "main".into(),
                sync_counts: None,
                agents: vec![AgentView {
                    controller: agent,
                    elicitations: Vec::new(),
                }],
            }];
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                }),
                window,
                cx,
            );
            assert!(this.advance.enabled);
            this.set_auto_advance(false, cx);
            this.set_send_key(SendKey::CtrlEnter, cx);
            this.set_reduced_motion(true, cx);
            assert!(cx.reduce_motion());
            this.persistence.wait().unwrap();
        })
    });
    let (saved, _) = config::load().expect("changing a setting should save the config");
    assert_eq!(saved.send_key, SendKey::CtrlEnter);
    assert!(!saved.auto_advance);
    assert!(saved.reduced_motion);

    type_draft("first", cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(draft(cx), "first\n", "Enter should add a line");
    cx.simulate_keystrokes("shift-enter");
    assert!(pending(cx).is_empty());
    cx.simulate_keystrokes("secondary-enter");
    assert_eq!(pending(cx), [Prompt::from("first\n")]);
    assert!(draft(cx).is_empty());

    for (send_key, keystroke) in [
        (SendKey::ShiftEnter, "shift-enter"),
        (SendKey::AltEnter, "alt-enter"),
    ] {
        cx.update(|_, cx| workspace.update(cx, |this, cx| this.set_send_key(send_key, cx)));
        type_draft("line", cx);
        cx.simulate_keystrokes("enter");
        assert_eq!(draft(cx), "line\n", "{send_key:?}: Enter should add a line");
        cx.simulate_keystrokes(keystroke);
        assert!(draft(cx).is_empty(), "{send_key:?} should send");
    }

    cx.update(|window, cx| workspace.update(cx, |this, cx| this.reset_settings(window, cx)));
    type_draft("second", cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(pending(cx).len(), 4);
    assert_eq!(pending(cx)[3], Prompt::from("second"));
    cx.simulate_keystrokes("up");
    assert_eq!(draft(cx), "second");
    assert_eq!(pending(cx).len(), 3, "editing must dequeue the original");
    type_draft("edited second", cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        pending(cx).len(),
        4,
        "resubmitting must not duplicate the prompt"
    );
    assert_eq!(pending(cx)[3], Prompt::from("edited second"));

    // The button's handler restores attachments and refuses stale clicks or drafts.
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let agent = &mut this.projects[0].agents[0];
            let agent_id = agent.config.id;
            let prompt = Prompt {
                text: "with attachments\n🙂".into(),
                images: vec![ChatImage {
                    mime_type: "image/png".into(),
                    sha256: "queued-image".into(),
                }],
                files: vec![ChatFile {
                    audio: None,
                    name: "notes.txt".into(),
                    uri: "file:///notes.txt".into(),
                    text: Some("notes".into()),
                }],
            };
            agent.config.pending_prompts[1] = prompt.clone();
            agent.config.prompt_history[1] = prompt.text.clone();
            this.edit_queued_prompt(agent_id, 0, &prompt, window, cx);
            assert_eq!(this.projects[0].agents[0].config.pending_prompts.len(), 4);
            this.conversation
                .composer
                .update(cx, |input, cx| input.set_value("draft", window, cx));
            this.edit_queued_prompt(agent_id, 1, &prompt, window, cx);
            assert_eq!(
                this.conversation.composer.read(cx).value().as_ref(),
                "draft"
            );
            this.conversation
                .composer
                .update(cx, |input, cx| input.set_value("", window, cx));
            this.draft_files.insert(agent_id, prompt.files.clone());
            this.edit_queued_prompt(agent_id, 1, &prompt, window, cx);
            assert_eq!(this.projects[0].agents[0].config.pending_prompts.len(), 4);
            this.draft_files.remove(&agent_id);
            this.edit_queued_prompt(agent_id, 1, &prompt, window, cx);
            assert_eq!(this.projects[0].agents[0].config.pending_prompts.len(), 3);
            assert_eq!(
                this.conversation.composer.read(cx).value().as_ref(),
                prompt.text
            );
            assert_eq!(
                this.conversation.composer.read(cx).cursor_position(),
                Position::new(1, 1)
            );
            assert_eq!(this.draft_images[&agent_id], prompt.images);
            assert_eq!(this.draft_files[&agent_id], prompt.files);
            assert!(this.conversation.prompt_recall.is_none());
            assert!(
                !this.projects[0].agents[0]
                    .config
                    .prompt_history
                    .contains(&prompt.text)
            );
            this.send_prompt(window, cx);
            assert_eq!(
                this.projects[0].agents[0].config.pending_prompts.last(),
                Some(&prompt)
            );
        });
    });
    cx.update(|_, cx| workspace.update(cx, |this, _| this.persistence.wait().unwrap()));
    let (saved, _) = config::load().unwrap();
    assert_eq!(saved.send_key, SendKey::Enter);
    assert!(saved.auto_advance);
    assert_eq!(saved.font_scale, 1.0);
    assert!(!saved.reduced_motion);
    assert!(cx.update(|_, cx| !cx.reduce_motion()));

    let selected_text_size = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .settings
                .as_ref()
                .and_then(|page| page.text_size.read(cx).selected_value().copied())
        })
    };
    let selected_theme = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .settings
                .as_ref()
                .and_then(|page| page.theme.read(cx).selected_value().copied())
        })
    };
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.select_theme(crate::appearance::Choice::Dracula, cx);
            this.open_settings(window, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(selected_theme(cx), Some(crate::appearance::Choice::Dracula));
    assert_eq!(selected_text_size(cx), Some(100));
    cx.dispatch_action(ZoomIn);
    assert_eq!(
        selected_text_size(cx),
        Some(110),
        "zoom shortcuts should move the text size dropdown"
    );
    cx.update(|_, cx| {
        workspace.update(cx, |this, cx| {
            this.conversation.toggled_thought_rows.insert((1, 0));
            this.conversation.toggled_tool_groups.insert((1, 1));
            this.set_thoughts_expanded(true, cx);
            this.set_tool_activity_expanded(false, cx);
            this.set_diff_layout(DiffPresentation::Split, cx);
            this.set_nested_sidebar(false, cx);
            assert!(this.conversation.toggled_thought_rows.is_empty());
            assert!(this.conversation.toggled_tool_groups.is_empty());
            assert_eq!(this.diff.presentation, DiffPresentation::Split);
            this.persistence.wait().unwrap();
        })
    });
    let (saved, _) = config::load().unwrap();
    assert!(saved.thoughts_expanded);
    assert!(!saved.tool_activity_expanded);
    assert_eq!(saved.diff_layout, DiffPresentation::Split);
    assert!(!saved.nested_sidebar);
    let default_font = cx.update(|_, cx| Theme::global(cx).font_family.clone());
    cx.update(|_, cx| {
        workspace.update(cx, |this, cx| {
            this.set_font(Some("Agentaps Test Sans".into()), cx)
        });
        assert_eq!(Theme::global(cx).font_family.as_ref(), "Agentaps Test Sans");
        workspace.update(cx, |this, _| this.persistence.wait().unwrap());
    });
    assert_eq!(
        config::load().unwrap().0.font.as_deref(),
        Some("Agentaps Test Sans")
    );
    cx.update(|window, cx| workspace.update(cx, |this, cx| this.reset_settings(window, cx)));
    assert_eq!(
        cx.update(|_, cx| Theme::global(cx).font_family.clone()),
        default_font
    );
    cx.update(|_, cx| {
        let this = workspace.read(cx);
        assert!(!this.conversation.thoughts_expanded);
        assert!(this.conversation.tool_activity_expanded);
        assert_eq!(this.diff.presentation, DiffPresentation::Unified);
        assert!(this.nested_sidebar);
    });
    assert_eq!(selected_text_size(cx), Some(100));
    assert_eq!(
        selected_theme(cx),
        Some(crate::appearance::Choice::Agentaps)
    );
    cx.update(|_, cx| workspace.update(cx, |this, _| this.persistence.wait().unwrap()));
    let (saved, _) = config::load().unwrap();
    assert_eq!(saved.theme, crate::appearance::Choice::Agentaps);
    assert!(saved.nested_sidebar);
    cx.simulate_keystrokes("escape");
    assert_eq!(selected_text_size(cx), None);
    cx.update(|window, cx| workspace.update(cx, |this, cx| this.open_settings(window, cx)));
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.settings.as_mut().unwrap().section = settings::SettingsSection::Agents;
            let page = this.settings.as_ref().unwrap();
            let claude = page.claude_executable.clone();
            let name = page.new_agent_name.clone();
            let command = page.new_agent_command.clone();
            claude.update(cx, |input, cx| input.focus(window, cx));
            name.update(cx, |input, cx| input.set_value("Wrapped Codex", window, cx));
            command.update(cx, |input, cx| {
                input.set_value("codex-wrapper --profile 'work laptop'", window, cx)
            });
        })
    });
    cx.run_until_parked();
    cx.simulate_input("  /opt/claude  ");
    cx.simulate_keystrokes("enter");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.add_saved_agent(window, cx);
            this.set_theme_source(ThemeSource::Qt, cx);
            assert_eq!(this.claude_executable.as_deref(), Some("/opt/claude"));
            let choice = &this.picker.available_agents[0];
            assert_eq!(choice.name, "Wrapped Codex");
            assert_eq!(choice.detail, "Saved in settings");
            assert_eq!(
                choice.command,
                ["codex-wrapper", "--profile", "work laptop"]
            );
            let page = this.settings.as_ref().unwrap();
            assert!(page.new_agent_name.read(cx).value().is_empty());
            this.persistence.wait().unwrap();
        })
    });
    let (saved, _) = config::load().unwrap();
    assert_eq!(saved.claude_executable.as_deref(), Some("/opt/claude"));
    assert_eq!(saved.saved_agents.len(), 1);
    assert_eq!(saved.theme_source, ThemeSource::Qt);
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.set_agent_executable(KnownAgent::OpenCode, Some("/opt/opencode".into()), cx);
            let opencode = this
                .picker
                .available_agents
                .iter()
                .find(|choice| choice.name == "OpenCode")
                .unwrap();
            assert_eq!(opencode.command, ["/opt/opencode", "acp"]);
            this.remove_saved_agent(0, cx);
            assert!(
                this.picker
                    .available_agents
                    .iter()
                    .all(|choice| choice.name != "Wrapped Codex")
            );
            this.reset_settings(window, cx);
            assert!(this.claude_executable.is_none());
            assert!(this.agent_executables.is_empty());
            assert_eq!(this.theme_source, ThemeSource::Automatic);
            let page = this.settings.as_ref().unwrap();
            assert!(page.claude_executable.read(cx).value().is_empty());
        })
    });
    cx.update(|window, cx| workspace.update(cx, |this, cx| this.close_settings(window, cx)));
}

fn verify_notifications_for_background_sessions(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    let finish = |agent_id: u64, cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |this, cx| {
                let before = this.attention(agent_id);
                this.agent_mut(agent_id).unwrap().0.status = Status::Done;
                this.notify_attention(agent_id, before, window, cx);
                this.agent_mut(agent_id).unwrap().0.status = Status::Idle;
                this.poll_completions(window, cx);
            })
        })
    };
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let agents = [401, 402].map(|id| {
                let mut agent = test_agent(ProtocolVersion::V2);
                agent.config.id = id;
                agent.config.command.clear();
                agent.config.custom_title = Some(format!("Session {id}"));
                AgentView {
                    controller: agent,
                    elicitations: Vec::new(),
                }
            });
            this.projects = vec![ProjectView {
                marker: Default::default(),
                path: path.to_owned(),
                ssh_host: None,
                branch: "main".into(),
                sync_counts: None,
                agents: agents.into(),
            }];
            this.set_notifications(true, cx);
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                }),
                window,
                cx,
            );
        })
    });

    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let shown = cx.shown_system_notifications().len();
    finish(401, cx);
    assert_eq!(
        cx.shown_system_notifications().len(),
        shown,
        "the session on screen should not notify"
    );
    cx.deactivate_window();
    finish(401, cx);
    assert_eq!(
        cx.shown_system_notifications().len(),
        shown + 1,
        "a session in a background window should notify"
    );
    finish(402, cx);
    let notification = cx.shown_system_notifications().last().cloned().unwrap();
    assert_eq!(
        notification.title.as_ref(),
        format!(
            "{}: Session 402",
            path.file_name().unwrap().to_string_lossy()
        )
    );
    assert_eq!(notification.body.as_ref(), "Finished");

    cx.simulate_system_notification_response(gpui_kit::SystemNotificationResponse {
        tag: notification.tag,
        action_id: None,
    });
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| workspace.read(cx).view.displayed_session()),
        Some(SessionLocation {
            project_index: 0,
            agent_index: 1,
        })
    );

    cx.update(|_, cx| workspace.update(cx, |this, cx| this.set_notifications(false, cx)));
    let shown = cx.shown_system_notifications().len();
    cx.deactivate_window();
    finish(401, cx);
    finish(402, cx);
    assert_eq!(cx.shown_system_notifications().len(), shown);
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(this.pending_completions, HashSet::from([401, 402]));
            this.open_settings(window, cx);
            window.activate_window();
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.poll_completions(window, cx);
            assert_eq!(this.pending_completions, HashSet::from([401, 402]));
            this.close_settings(window, cx);
            this.poll_completions(window, cx);
            assert_eq!(this.pending_completions, HashSet::from([401]));
            this.acknowledge_completions(cx);
            assert!(this.pending_completions.is_empty());
        })
    });
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.open_settings(window, cx);
            let agent = &mut this.projects[0].agents[1];
            agent.active_work = true;
            agent.status = Status::Done;
            this.mark_displayed_agent_viewed();
            assert_eq!(this.projects[0].agents[1].status, Status::Done);
            this.handle_escape(window, cx);
            assert!(this.projects[0].agents[1].active_work);
            assert!(!this.projects[0].agents[1].cancel_requested);
            this.close_settings(window, cx);
            this.projects[0].agents[1].active_work = false;
        })
    });
}

fn verify_streaming_reply_scroll(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{ScrollDelta, ScrollWheelEvent, point};

    let list = cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let mut agent = test_agent(ProtocolVersion::V2);
            agent.config.id = 501;
            agent.log(Role::Agent, "A long reply.\n\n".repeat(100));
            this.projects = vec![ProjectView {
                marker: Default::default(),
                path: path.to_owned(),
                ssh_host: None,
                branch: "main".into(),
                sync_counts: None,
                agents: vec![AgentView {
                    controller: agent,
                    elicitations: Vec::new(),
                }],
            }];
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                }),
                window,
                cx,
            );
            this.conversation.chat_list.clone()
        })
    });
    let stream = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| {
            workspace.update(cx, |this, cx| {
                this.projects[0].agents[0].messages[0]
                    .text
                    .push_str("More text.\n\n");
                cx.notify();
            })
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    stream(cx);
    let end = list.max_offset_for_scrollbar().y;
    assert!(end > px(500.));
    list.scrollbar_drag_started();
    list.set_offset_from_scrollbar(point(px(0.), -end / 2.));
    stream(cx);
    assert_eq!(list.logical_scroll_top().offset_in_item, end / 2.);
    list.set_offset_from_scrollbar(point(px(0.), -end));
    list.scrollbar_drag_ended();
    stream(cx);
    assert!(list.max_offset_for_scrollbar().y > end);
    assert_eq!(list.is_scrolled_to_end(), Some(true));

    // Even a small wheel movement away from the bottom should pause following.
    let wheel = |delta| ScrollWheelEvent {
        position: list.viewport_bounds().center(),
        delta: ScrollDelta::Pixels(point(px(0.), delta)),
        ..Default::default()
    };
    let end = list.max_offset_for_scrollbar().y;
    cx.simulate_event(wheel(px(12.)));
    stream(cx);
    assert_eq!(list.logical_scroll_top().offset_in_item, end - px(12.));
    cx.simulate_event(wheel(-end));
    stream(cx);
    assert_eq!(list.is_scrolled_to_end(), Some(true));

    // Let the same reply grow across several virtual rows, then read an
    // earlier part while more rows are appended.
    let grow = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| {
            workspace.update(cx, |this, _| {
                this.projects[0].agents[0].messages[0]
                    .text
                    .push_str(&"A paragraph in the same response.\n\n".repeat(300));
            })
        });
        stream(cx);
    };
    grow(cx);
    let count = list.item_count();
    assert!(count > 3);
    assert!(list.is_following_tail());
    list.scroll_to(gpui_kit::ListOffset {
        item_ix: 1,
        offset_in_item: px(100.),
    });
    grow(cx);
    assert!(list.item_count() > count);
    assert_eq!(list.logical_scroll_top().item_ix, 1);
    assert_eq!(list.logical_scroll_top().offset_in_item, px(100.));
    list.scrollbar_drag_started();
    list.set_offset_from_scrollbar(point(px(0.), -list.max_offset_for_scrollbar().y));
    list.scrollbar_drag_ended();
    stream(cx);
    assert!(list.is_following_tail());

    // A single unfinished fence should also grow by rows. Scrolling back to
    // the bottom resumes following while the agent is still writing code.
    let code = "let value = 42;\n".repeat(1000);
    let append_code = |cx: &mut gpui_kit::VisualTestContext, prefix: &str| {
        cx.update(|_, cx| {
            workspace.update(cx, |this, _| {
                let text = &mut this.projects[0].agents[0].messages[0].text;
                text.push_str(prefix);
                text.push_str(&code);
            })
        });
        stream(cx);
    };
    let count = list.item_count();
    append_code(cx, "\n```rust\n");
    assert!(list.item_count() > count + 4);
    assert!(list.is_following_tail());
    list.scroll_to(gpui_kit::ListOffset {
        item_ix: count + 2,
        offset_in_item: px(50.),
    });
    append_code(cx, "");
    assert_eq!(list.logical_scroll_top().item_ix, count + 2);
    assert_eq!(list.logical_scroll_top().offset_in_item, px(50.));
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click("jump-to-bottom", cx);
    });
    append_code(cx, "");
    assert!(list.is_following_tail());
}

fn verify_repository_cloning(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    let (original_pane, clone_pane) = cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let original = this.pane_id;
            this.pane_bounds.insert(
                original,
                std::rc::Rc::new(std::cell::Cell::new(Bounds::new(
                    Default::default(),
                    size(px(1200.), px(800.)),
                ))),
            );
            this.split_pane(crate::panes::Direction::Right, window, cx);
            (original, this.pane_id)
        })
    });
    assert_ne!(original_pane, clone_pane);
    let source = path.join("clone-source");
    assert!(
        std::process::Command::new("git")
            .args(["init", "--quiet"])
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.open_clone(window, cx);
            this.start_clone(cx);
            assert!(this.picker.clone.error.is_some());
            this.picker.input.update(cx, |input, cx| {
                input.set_value(source.to_string_lossy().to_string(), window, cx);
                cx.emit(InputEvent::Change);
            });
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(
                this.picker.clone.name.read(cx).value().as_ref(),
                "clone-source"
            );
            this.picker
                .clone
                .name
                .update(cx, |input, cx| input.set_value("my-project", window, cx));
            this.picker.input.update(cx, |input, cx| {
                input.set_value("https://example.com/other.git", window, cx);
                cx.emit(InputEvent::Change);
            });
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(
                this.picker.clone.name.read(cx).value().as_ref(),
                "my-project",
                "editing the URL preserves the custom destination name"
            );
            this.picker.input.update(cx, |input, cx| {
                input.set_value(source.to_string_lossy().to_string(), window, cx);
                cx.emit(InputEvent::Change);
            });
            this.choose_clone_parent(window, cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths());
    cx.update(|_, cx| {
        workspace.update(cx, |this, cx| {
            this.activate_pane(original_pane, cx);
        })
    });
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files && !options.multiple);
        Some(vec![path.to_owned()])
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(
                this.pane_id, original_pane,
                "the destination chooser must preserve focus"
            );
            assert!(this.picker.clone.parent.is_none());
            this.activate_pane(clone_pane, cx);
            assert_eq!(this.picker.clone.parent.as_deref(), Some(path));
            this.start_clone(cx);
            assert!(this.picker.clone.task.is_some());
            // Repeated Enter cannot start a second clone.
            this.start_clone(cx);
            this.activate_pane(original_pane, cx);
            window.focus(&this.workspace_focus, cx);
        })
    });
    let start = Instant::now();
    loop {
        let running = cx.update(|window, cx| {
            workspace.update(cx, |this, cx| {
                this.tick_panes(window, cx);
                assert_eq!(this.pane_id, original_pane);
                assert_eq!(window.focused(cx), Some(this.workspace_focus.clone()));
                this.with_pane(clone_pane, cx, |this, _| this.picker.clone.task.is_some())
                    .unwrap()
            })
        });
        if !running {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.activate_pane(clone_pane, cx);
            assert_eq!(this.picker.clone.error, None);
            let WorkspaceView::NewSession {
                step: PickerStep::Agents { project_index },
                ..
            } = this.view
            else {
                panic!("successful cloning must open the agent picker");
            };
            assert_eq!(
                this.projects[project_index].path,
                path.join("my-project").canonicalize().unwrap()
            );
            assert!(this.projects[project_index].agents.is_empty());
            assert!(path.join("my-project/.git").is_dir());
            this.open_clone(window, cx);
            this.back_from_picker(window, cx);
            assert!(matches!(
                this.view,
                WorkspaceView::NewSession {
                    step: PickerStep::Folders,
                    ..
                }
            ));
            this.close_pane(window, cx);
            assert_eq!(this.pane_id, original_pane);
        })
    });
}

fn setup_auto_advance(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    use crate::panes::{Direction, Layout, Node};

    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.settings = None;
            this.diff.visible = false;
            this.key_bindings.clear();
            this.set_send_key(SendKey::Enter, cx);
            this.sync_composer_send_key(cx);
            this.deferred_connections.clear();
            assert!(this.config().auto_advance);
            this.advance = advance::AutoAdvance::new(this.advance.enabled);
            this.view = WorkspaceView::Empty;
            this.inactive_panes.clear();
            this.projects = (8901..=8904)
                .map(|id| {
                    let mut controller = test_agent(ProtocolVersion::V1);
                    controller.config.id = id;
                    if id != 8901 {
                        controller.handle_prompt_response(&json!({"stopReason":"end_turn"}));
                    }
                    ProjectView {
                        marker: Default::default(),
                        path: path.join(id.to_string()),
                        ssh_host: None,
                        branch: "main".into(),
                        sync_counts: None,
                        agents: vec![AgentView {
                            controller,
                            elicitations: vec![],
                        }],
                    }
                })
                .collect();
            this.sidebar_order = vec![8901, 8902, 8903, 8904];
            this.restore_panes(
                Some(Layout {
                    root: Node::Split {
                        id: 1,
                        direction: Direction::Right,
                        ratio: 0.5,
                        first: Box::new(Node::Pane {
                            marker: Default::default(),
                            id: 2,
                            session: Some(8901),
                        }),
                        second: Box::new(Node::Pane {
                            marker: Default::default(),
                            id: 3,
                            session: Some(8902),
                        }),
                    },
                    focused: 2,
                }),
                window,
                cx,
            );
            this.focus_session_input(window, cx);
        })
    });
    cx.run_until_parked();
}

fn verify_auto_advance(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    use gpui_kit::test::TestWindowExt;

    fn finish(
        this: &mut Workspace,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let id = this.projects[index].agents[0].config.id;
        let before = this.attention(id);
        this.projects[index].agents[0].handle_prompt_response(&json!({"stopReason":"end_turn"}));
        this.notify_attention(id, before, window, cx);
    }

    let session = |project_index| SessionLocation {
        project_index,
        agent_index: 0,
    };

    // A cached destination must not replace a picker opened in the other pane.
    setup_auto_advance(workspace, path, cx);
    cx.simulate_keystrokes("x");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(this.advance_destination(cx), Some(session(1)));
            this.show_session(session(1), window, cx);
            this.open_clone(window, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| this.show_session(session(0), window, cx))
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(this.view.displayed_session(), Some(session(0)));
            assert_eq!(
                this.projects[0].agents[0].config.pending_prompts,
                [Prompt::from("x")]
            );
            assert!(matches!(
                this.with_pane(3, cx, |this, _| this.view),
                Some(WorkspaceView::NewSession {
                    step: PickerStep::CloneRepository,
                    ..
                })
            ));
        })
    });

    // A held pane cannot start or prolong a wait. The last eligible
    // background agent can also disappear without sending a result.
    for background_busy in [false, true] {
        setup_auto_advance(workspace, path, cx);
        cx.update(|window, cx| {
            workspace.update(cx, |this, cx| {
                this.toggle_hold(cx);
                let background = &mut this.projects[2].agents[0];
                if background_busy {
                    background.status = Status::Working;
                    background.active_work = true;
                } else {
                    background.mark_viewed();
                }
                this.projects[3].agents[0].mark_viewed();
                this.show_session(session(1), window, cx);
                this.review_and_advance(window, cx);
                if background_busy {
                    assert_eq!(this.advance.waiting, Some(8902));
                    this.set_archived(2, 0, true, window, cx);
                }
                assert_eq!(this.advance.waiting, None);
                finish(this, 0, window, cx);
                assert_eq!(this.view.displayed_session(), Some(session(1)));
                assert_eq!(this.advance.waiting, None);
            })
        });
    }

    // A mouse review can start with keyboard focus outside the composer.
    setup_auto_advance(workspace, path, cx);
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.projects[2].agents[0].mark_viewed();
            this.projects[3].agents[0].mark_viewed();
            this.show_session(session(1), window, cx);
            this.search_sessions(&SearchSessions, window, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(!workspace.read(cx).composer_focused(window, cx));
        window.click(("review-result", 8902u64), cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(this.advance.waiting, Some(8902));
            finish(this, 0, window, cx);
            assert_eq!(this.view.displayed_session(), Some(session(0)));
            assert!(this.composer_focused(window, cx));
            assert_eq!(this.advance.waiting, None);
        })
    });

    // A file starts a draft just like the first keystroke.
    setup_auto_advance(workspace, path, cx);
    cx.simulate_keystrokes("a enter");
    cx.run_until_parked();
    let file = path.join("handoff.txt");
    std::fs::write(&file, "Attached").unwrap();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.drop_paths(
                &gpui_kit::ExternalPaths([file].into_iter().collect()),
                window,
                cx,
            );
            assert_eq!(this.pane_session(2), Some(session(2)));
            assert_eq!(this.advance_destination(cx), Some(session(2)));
            assert_eq!(this.view.displayed_session(), Some(session(1)));
            assert!(this.composer_focused(window, cx));
            this.projects[1].agents[0].status = Status::Connecting;
            this.send_prompt(window, cx);
            let queued = &this.projects[1].agents[0].config.pending_prompts;
            assert_eq!(queued[0].files[0].name, "handoff.txt");
            assert_eq!(this.view.displayed_session(), Some(session(2)));
            assert_eq!(this.pane_session(3), Some(session(1)));
        })
    });

    setup_auto_advance(workspace, path, cx);
    cx.simulate_keystrokes("a enter");
    cx.run_until_parked();
    cx.update(|window, cx| {
        let this = workspace.read(cx);
        assert_eq!(
            this.projects[0].agents[0].config.pending_prompts,
            [Prompt::from("a")]
        );
        assert_eq!(
            this.pane_session(2),
            Some(session(0)),
            "keep the sent conversation while reading"
        );
        assert_eq!(this.view.displayed_session(), Some(session(1)));
        assert!(this.composer_focused(window, cx));
        assert!(
            this.projects[1].agents[0].reviewable(),
            "focus alone does not review a turn"
        );
    });
    cx.simulate_keystrokes("b");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(this.pane_session(2), Some(session(2)));
            assert_eq!(this.advance_destination(cx), Some(session(2)));
            assert!(this.composer_focused(window, cx));
            assert_eq!(this.conversation.composer.read(cx).value().as_ref(), "b");
            // A new question must not redirect an existing draft.
            this.projects[3].agents[0].permissions.push(Permission {
                request_id: json!(9),
                title: "Run tests?".into(),
                description: None,
                options: vec![],
            });
            assert_eq!(this.advance_destination(cx), Some(session(2)));
            // A failed send must leave the draft and focus intact.
            this.send_prompt(window, cx);
            assert_eq!(this.view.displayed_session(), Some(session(1)));
            assert_eq!(this.conversation.composer.read(cx).value().as_ref(), "b");
            this.projects[1].agents[0].status = Status::Connecting;
        });
    });
    cx.simulate_keystrokes("alt-,");
    cx.update(|_, cx| {
        let this = workspace.read(cx);
        assert_eq!(this.view.displayed_session(), Some(session(0)));
        assert_eq!(this.session_composers[&8902].read(cx).value().as_ref(), "b");
    });
    cx.simulate_keystrokes("alt-. ctrl-shift-enter");
    cx.run_until_parked();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(this.view.displayed_session(), Some(session(1)));
            assert_eq!(
                this.projects[1].agents[0].config.pending_prompts,
                [Prompt::from("b")]
            );
            this.show_session(session(2), window, cx);
            this.toggle_hold(cx);
            this.review_and_advance(window, cx);
            assert_eq!(this.view.displayed_session(), Some(session(2)));
            assert_eq!(this.projects[2].agents[0].status, Status::Idle);
            this.toggle_hold(cx);
            this.show_session(session(1), window, cx);
            this.show_session(session(0), window, cx);
            this.conversation
                .composer
                .update(cx, |input, cx| input.set_value("c", window, cx));
            this.prepare_advance(window, cx);
            assert_eq!(this.advance_destination(cx), Some(session(3)));
            this.projects[3].agents[0].permissions.clear();
            this.projects[3].agents[0].status = Status::Working;
            this.projects[2].agents[0].status = Status::Done;
            assert_eq!(
                this.advance_destination(cx),
                None,
                "a stale target does not fall through to another project"
            );
            this.send_prompt(window, cx);
            assert_eq!(this.view.displayed_session(), Some(session(0)));

            // Finish the right pane and leave no other ready sessions.
            this.projects[2].agents[0].status = Status::Working;
            let right = &mut this.projects[1].agents[0];
            right.config.pending_prompts.clear();
            right.handle_prompt_response(&json!({"stopReason":"end_turn"}));
            this.conversation
                .composer
                .update(cx, |input, cx| input.set_value("d", window, cx));
            this.prepare_advance(window, cx);
            this.send_prompt(window, cx);
            assert_eq!(this.view.displayed_session(), Some(session(1)));
        });
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("e");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(this.advance_destination(cx), None);
            finish(this, 2, window, cx);
            assert_eq!(this.pane_session(2), Some(session(2)));
            assert_eq!(this.view.displayed_session(), Some(session(1)));
            assert!(this.composer_focused(window, cx));
            assert_eq!(this.conversation.composer.read(cx).value().as_ref(), "e");
            assert_eq!(
                this.advance_destination(cx),
                None,
                "a late result cannot change a draft's send action"
            );
            // Send the last reply while every other session is busy.
            this.projects[2].agents[0].status = Status::Working;
            this.projects[2].agents[0].active_work = true;
            this.projects[1].agents[0].status = Status::Connecting;
            this.send_prompt(window, cx);
            finish(this, 0, window, cx);
            assert!(!this.projects[0].agents[0].config.pending_prompts.is_empty());
            assert_eq!(this.view.displayed_session(), Some(session(1)));
            finish(this, 2, window, cx);
            assert_eq!(
                this.view.displayed_session(),
                Some(session(2)),
                "focus the other pane when it finishes first"
            );
            assert!(this.composer_focused(window, cx));
            this.projects[2].agents[0].status = Status::Connecting;
        });
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("f enter");
    cx.run_until_parked();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            finish(this, 3, window, cx);
            assert_eq!(this.pane_session(2), Some(session(2)));
            assert_eq!(this.pane_session(3), Some(session(3)));
            assert_eq!(this.view.displayed_session(), Some(session(3)));
            assert!(this.composer_focused(window, cx));

            this.projects[2].agents[0].config.pending_prompts.clear();
            finish(this, 2, window, cx);
            assert_eq!(
                this.view.displayed_session(),
                Some(session(3)),
                "stay on the first result"
            );
            this.projects[2].agents[0].status = Status::Working;
            this.projects[2].agents[0].active_work = true;
            this.projects[3].agents[0].status = Status::Connecting;
        });
    });
    cx.simulate_keystrokes("g");
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        window
            .within(("advance-action", 8904u64))
            .click("popup", cx);
        let mut menu = window.within("popup-menu");
        assert_eq!(menu.find(0usize).label(), Some("Send & stay"));
        assert_eq!(menu.find(1usize).label(), Some("Previous session"));
        assert_eq!(menu.find(2usize).label(), Some("Hold this pane"));
        menu.click(0usize, cx);
        workspace.update(cx, |this, cx| {
            assert_eq!(
                this.projects[3].agents[0].config.pending_prompts,
                [Prompt::from("g")]
            );
            finish(this, 2, window, cx);
            assert_eq!(
                this.view.displayed_session(),
                Some(session(3)),
                "send and stay"
            );
            this.projects[2].agents[0].status = Status::Working;
            this.projects[2].agents[0].active_work = true;
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(workspace.read(cx).composer_focused(window, cx));
        assert!(window.try_find(("advance-menu", 8904u64)).is_none());
    });
    cx.simulate_keystrokes("h enter");
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("advance-menu", 8904u64)).label(),
            Some("Waiting…")
        );
        assert!(window.try_find(("advance-menu", 8903u64)).is_none());
    });
    cx.simulate_keystrokes("i");
    cx.run_until_parked();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            finish(this, 2, window, cx);
            assert_eq!(this.view.displayed_session(), Some(session(3)));
            assert_eq!(this.conversation.composer.read(cx).value().as_ref(), "i");
            this.set_auto_advance(false, cx);
            this.show_session(session(2), window, cx);
            assert_eq!(this.projects[2].agents[0].status, Status::Idle);
            this.persistence.wait().unwrap();
        });
    });
}

fn verify_split_panes(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    use crate::panes::{Direction, Layout, Node};
    let first_file = path.join("first-pane.txt");
    let second_file = path.join("second-pane.txt");
    std::fs::write(&first_file, "First pane attachment").unwrap();
    std::fs::write(&second_file, "Second pane attachment").unwrap();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let mut agents = Vec::new();
            for id in [701, 702] {
                let mut agent = test_agent(ProtocolVersion::V2);
                agent.config.id = id;
                agent.status = Status::Connecting;
                agent.active_work = false;
                for index in 0..40 {
                    agent.log(Role::User, format!("Session {id}, message {index}"));
                }
                agents.push(AgentView {
                    controller: agent,
                    elicitations: Vec::new(),
                });
            }
            this.projects = vec![ProjectView {
                marker: Default::default(),
                path: path.to_owned(),
                ssh_host: None,
                branch: "main".into(),
                sync_counts: None,
                agents,
            }];
            this.sidebar_order = vec![701, 702];
            this.deferred_connections.clear();
            this.pane_layout = Layout::default();
            this.pane_id = 1;
            this.next_pane_id = 2;
            this.inactive_panes.clear();
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                }),
                window,
                cx,
            );
            this.pane_bounds.insert(
                1,
                std::rc::Rc::new(std::cell::Cell::new(Bounds::new(
                    Default::default(),
                    size(px(1200.), px(800.)),
                ))),
            );
            this.split_pane(Direction::Right, window, cx);
            assert_eq!(this.pane_id, 3);
            assert_eq!(
                this.view,
                WorkspaceView::NewSession {
                    step: PickerStep::Folders,
                    return_to: None,
                }
            );
            assert!(
                this.picker
                    .input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
            this.set_thoughts_expanded(true, cx);
            this.set_tool_activity_expanded(false, cx);
            this.with_pane(1, cx, |this, _| {
                assert!(this.conversation.thoughts_expanded);
                assert!(!this.conversation.tool_activity_expanded);
            });
            this.set_thoughts_expanded(false, cx);
            this.set_tool_activity_expanded(true, cx);
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 1,
                }),
                window,
                cx,
            );
            this.sync_chat_rows(0, 1);
            this.conversation.chat_list.scroll_to(gpui_kit::ListOffset {
                item_ix: 5,
                offset_in_item: px(0.),
            });
            this.conversation.composer.update(cx, |input, cx| {
                input.set_value("second pane prompt", window, cx);
                input.focus(window, cx);
            });
            this.with_pane(1, cx, |this, cx| {
                this.drop_paths(
                    &gpui_kit::ExternalPaths([first_file.clone()].into_iter().collect()),
                    window,
                    cx,
                );
                this.sync_chat_rows(0, 0);
                this.conversation.chat_list.scroll_to(gpui_kit::ListOffset {
                    item_ix: 12,
                    offset_in_item: px(0.),
                });
                this.conversation.composer.update(cx, |input, cx| {
                    input.set_value("first pane draft", window, cx)
                });
            });
            assert_eq!(
                this.pane_id, 3,
                "rendering another pane must preserve focus"
            );
            this.choose_attachments(window, cx);
        });
    });
    cx.run_until_parked();
    // The composer focused by keyboard remains the routing source even if the
    // sidebar/pane selection changes before its input event is delivered.
    cx.update(|_, cx| {
        workspace.update(cx, |this, cx| {
            this.activate_pane(1, cx);
        });
    });
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && options.multiple && !options.directories);
        Some(vec![second_file.clone()])
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        workspace.update(cx, |this, _| {
            assert_eq!(
                this.pane_layout.focused, 1,
                "the chooser must not steal pane focus"
            );
            assert_eq!(this.draft_files[&701][0].name, "first-pane.txt");
            assert_eq!(this.draft_files[&702][0].name, "second-pane.txt");
        })
    });
    cx.dispatch_action(Enter {
        secondary: false,
        shift: false,
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(this.pane_layout.focused, 3);
            assert_eq!(
                this.projects[0].agents[1].config.pending_prompts[0].text,
                "second pane prompt"
            );
            assert_eq!(
                this.projects[0].agents[1].config.pending_prompts[0].files[0].name,
                "second-pane.txt"
            );
            assert!(this.projects[0].agents[0].config.pending_prompts.is_empty());
            assert_eq!(this.conversation.chat_list.logical_scroll_top().item_ix, 5);
            this.with_pane(1, cx, |this, cx| {
                assert_eq!(
                    this.conversation.composer.read(cx).value().as_ref(),
                    "first pane draft"
                );
                assert_eq!(this.conversation.chat_list.logical_scroll_top().item_ix, 12);
            });
            // Sidebar selection focuses the existing pane instead of displaying
            // the same session in two panes.
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                }),
                window,
                cx,
            );
            assert_eq!(this.pane_id, 1);
            assert_eq!(
                this.saved_pane_layout().root.panes(),
                [(1, Some(701)), (3, Some(702))]
            );
            this.diff.visible = true;
            this.diff.counts = Some((99, 99));
            this.diff.loading = false;
            let first = SessionLocation {
                project_index: 0,
                agent_index: 0,
            };
            let second = SessionLocation {
                project_index: 0,
                agent_index: 1,
            };
            assert_eq!(this.session_pane(first), Some(1));
            assert_eq!(this.session_pane(second), Some(3));
            assert_eq!(this.pane_diff_counts(0), Some((99, 99)));
            this.diff
                .pane_counts
                .remember(path.to_owned(), this.diff.counts);
            this.diff.loading = true;
            assert_eq!(
                this.pane_diff_counts(0),
                Some((99, 99)),
                "refreshing must retain checkout totals"
            );
            this.diff.loading = false;
            this.with_pane(3, cx, |this, _| {
                assert_eq!(this.pane_diff_counts(0), Some((99, 99)));
                assert_eq!(this.session_pane(first), Some(1));
                assert_eq!(this.session_pane(second), Some(3));
            });
            let other_path = path.join("other-checkout");
            this.projects.push(ProjectView {
                marker: Default::default(),
                path: other_path.clone(),
                ssh_host: None,
                branch: "main".into(),
                sync_counts: None,
                agents: Vec::new(),
            });
            this.diff
                .pane_counts
                .counts
                .insert(other_path.clone(), (7, 2));
            assert_eq!(this.pane_diff_counts(1), Some((7, 2)));
            this.projects[1].ssh_host = Some("example.test".into());
            assert_eq!(this.pane_diff_counts(1), None);
            this.projects.pop();
            this.diff.pane_counts.counts.remove(&other_path);
            let request = this.diff.request_id;
            this.activate_pane(3, cx);
            assert!(this.diff.visible);
            assert_eq!(this.diff.request_id, request);
            assert_eq!(this.diff.counts, Some((99, 99)));
            this.persist();
            this.persistence.wait().unwrap();
        });
    });
    let saved = config::load().unwrap().0.pane_layout.unwrap();
    assert_eq!(saved.root.panes(), [(1, Some(701)), (3, Some(702))]);
    assert_eq!(saved.focused, 3);
    verify_pane_colors(workspace, cx);
    // Exercise pane-bound callbacks after closing their source pane.
    let callback = cx.update(|_, cx| {
        workspace.update(cx, |this, cx| {
            this.pane_listener(cx, |this, _: &(), window, cx| this.send_prompt(window, cx))
        })
    });
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.close_pane(window, cx);
            assert_eq!(this.pane_id, 1);
            assert!(matches!(this.pane_layout.root, Node::Pane { id: 1, .. }));
            assert!(!this.projects[0].agents[1].config.archived);
        });
        callback(&(), window, cx);
        workspace.update(cx, |this, cx| {
            assert_eq!(
                this.conversation.composer.read(cx).value().as_ref(),
                "first pane draft"
            );
            assert!(this.projects[0].agents[0].config.pending_prompts.is_empty());
            // A hidden session's draft follows it to another pane, and survives
            // closing that pane. Drafts belong to sessions, not presentation slots.
            let mut third = test_agent(ProtocolVersion::V2);
            third.config.id = 703;
            third.status = Status::Connecting;
            third.active_work = false;
            this.projects[0].agents.push(AgentView {
                controller: third,
                elicitations: Vec::new(),
            });
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 2,
                }),
                window,
                cx,
            );
            this.pane_bounds.insert(
                1,
                std::rc::Rc::new(std::cell::Cell::new(Bounds::new(
                    Default::default(),
                    size(px(800.), px(800.)),
                ))),
            );
            this.split_pane(Direction::Down, window, cx);
            let moved_pane = this.pane_id;
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                }),
                window,
                cx,
            );
            assert_eq!(this.pane_id, moved_pane);
            assert_eq!(this.draft_files[&701][0].name, "first-pane.txt");
            assert_eq!(
                this.conversation.composer.read(cx).value().as_ref(),
                "first pane draft"
            );
            this.close_pane(window, cx);
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                }),
                window,
                cx,
            );
            assert_eq!(
                this.conversation.composer.read(cx).value().as_ref(),
                "first pane draft"
            );
            let first = SessionLocation {
                project_index: 0,
                agent_index: 0,
            };
            let second = SessionLocation {
                project_index: 0,
                agent_index: 1,
            };
            // Sessions in the same checkout share the loaded diff, including
            // its viewer state, without needing a filesystem event.
            this.diff.visible = true;
            this.diff.loading = false;
            this.diff.set_source_files(vec![DiffFile {
                path: "changed.txt".into(),
                hunks: Vec::new(),
                note: None,
            }]);
            this.diff.file_stats = vec![(1, 0)];
            let documents = crate::diff_view::component_files(&this.diff.files).unwrap();
            this.diff
                .viewer
                .update(cx, |state, cx| state.set_files(documents, cx));
            this.diff.viewer.update(cx, |state, cx| {
                state.set_file_collapsed("changed.txt", false, cx);
                state.set_mode(DiffPresentation::Split.mode(), cx);
            });
            let mut files = this.diff.files.clone();
            files[0].note = Some("Binary file changed".into());
            files.push(DiffFile {
                path: "new.txt".into(),
                hunks: Vec::new(),
                note: None,
            });
            let documents = crate::diff_view::component_files(&files).unwrap();
            this.diff
                .tx
                .send((
                    this.diff.request_id,
                    Ok(DiffData::Full(files, vec![(0, 0), (0, 0)], documents)),
                ))
                .unwrap();
            assert!(this.diff.poll_results(cx));
            assert!(!this.diff.viewer.read(cx).is_file_collapsed("changed.txt"));
            assert!(this.diff.viewer.read(cx).is_file_collapsed("new.txt"));
            assert_eq!(
                this.diff.viewer.read(cx).mode(),
                DiffPresentation::Split.mode()
            );
            let viewer = this.diff.viewer.entity_id();
            let request = this.diff.request_id;
            this.set_view(WorkspaceView::Conversation(second), window, cx);
            assert!(this.diff.visible);
            assert_eq!(this.diff.viewer.entity_id(), viewer);
            assert_eq!(this.diff.request_id, request);
            assert_eq!(
                this.diff.viewer.read(cx).files()[0].path().as_ref(),
                "changed.txt"
            );
            this.set_view(WorkspaceView::Conversation(first), window, cx);

            // A picker reserves its previous session. Selecting that session
            // from another pane must reveal it in its original pane.
            this.open_picker(PickerStep::Folders, window, cx);
            this.split_pane(Direction::Right, window, cx);
            let other_pane = this.pane_id;
            this.set_view(WorkspaceView::Conversation(second), window, cx);
            this.set_view(WorkspaceView::Conversation(first), window, cx);
            assert_eq!(this.pane_id, 1);
            assert_eq!(this.view.displayed_session(), Some(first));
            assert_eq!(
                this.saved_pane_layout().root.panes(),
                [(1, Some(701)), (other_pane, Some(702))]
            );
            assert_eq!(
                this.conversation.composer.read(cx).value().as_ref(),
                "first pane draft"
            );
            this.activate_pane(other_pane, cx);
            this.close_pane(window, cx);

            // Archived sessions disappear from their pane without affecting
            // another session or an agent process.
            this.projects[0].agents[0].config.archived = true;
            this.render_panes(window, cx);
            assert_eq!(this.view, WorkspaceView::Empty);
            this.restore_panes(Some(saved.clone()), window, cx);
            assert_eq!(this.pane_layout.focused, 3);
            assert_eq!(
                this.saved_pane_layout().root.panes(),
                [(2, None), (3, Some(702))]
            );
            assert_eq!(this.view.displayed_session().unwrap().agent_index, 1);
            this.close_pane(window, cx);
            assert_eq!(this.view, WorkspaceView::Empty);
        });
    });
}

fn verify_pane_colors(workspace: &Entity<Workspace>, cx: &mut gpui_kit::VisualTestContext) {
    use gpui_kit::test::TestWindowExt as _;

    let size_before = cx.update(|window, _| window.viewport_size());
    cx.simulate_resize(size(px(1800.), px(1000.)));
    let project_marker = cx.update(|_, cx| {
        workspace.update(cx, |this, cx| {
            this.sidebar_hidden = false;
            this.sidebar_active_only = false;
            this.diff.visible = false;
            cx.notify();
            this.projects[0].marker
        })
    });
    for (keys, color) in [
        ("up up right down down enter", Some(ProjectColor::Violet)),
        ("up up right enter", None),
    ] {
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            window.click("session-menu-701", cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cx.update(|window, cx| {
            let this = workspace.read(cx);
            assert_eq!(this.projects[0].marker, project_marker);
            assert_eq!(
                this.config().pane_layout.unwrap().marker(1).unwrap().color,
                color
            );
            for (nested, focused) in [(false, 1), (true, 3)] {
                workspace.update(cx, |this, cx| {
                    this.set_nested_sidebar(nested, cx);
                    this.activate_pane(focused, cx);
                    this.focus_session_input(window, cx);
                });
                window.render_frame(cx);
                let palette = theme::palette(cx);
                let this = workspace.read(cx);
                let quads = window.painted_quads();
                for (id, session, expected) in [
                    (1, 701u64, color.unwrap_or(ProjectColor::Blue)),
                    (3, 702, ProjectColor::Orange),
                ] {
                    let fill = palette.pane_highlight(expected);
                    let row = window.find(("agent-title", session)).bounds().center();
                    let conversation = if this.pane_id == id {
                        &this.conversation
                    } else {
                        &this.inactive_panes[&id].conversation
                    };
                    let input = window
                        .find(("input", conversation.composer.entity_id()))
                        .bounds()
                        .center();
                    for point in [row, input] {
                        let point = point.scale(window.scale_factor());
                        assert!(
                            quads.iter().any(|quad| {
                                quad.background.as_solid() == Some(fill)
                                    && quad.bounds.contains(&point)
                            }),
                            "pane {id} and sidebar session {session} should both use {expected:?} at {point:?}"
                        );
                        let outlined = quads.iter().any(|quad| {
                            quad.border_color == palette.project_color(expected)
                                && quad.bounds.contains(&point)
                        });
                        assert_eq!(outlined, id == focused, "pane {id} at {point:?}");
                    }
                }
            }
        });
    }
    cx.simulate_resize(size_before);
}

#[cfg(unix)]
fn verify_archiving_releases_and_reconnects_agents(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let mut first = test_agent(ProtocolVersion::V2);
            first.config.id = 901;
            first.config.command = vec!["/bin/sh".into(), "-c".into(), "while IFS= read -r request; do :; done".into()];
            first.session_id = Some("archived-harness-session".into());
            first.config.session_id = first.session_id.clone();
            first.config.session_has_activity = true;
            first.config.pending_prompts.push("queued request".into());
            first.log(Role::User, "original request");
            let mut second = test_agent(ProtocolVersion::V2);
            second.config.id = 902;
            second.config.command.clear();
            this.projects = vec![ProjectView {
                marker: Default::default(),
                path: path.to_path_buf(), ssh_host: None, branch: "main".into(), sync_counts: None,
                agents: vec![AgentView { controller: first, elicitations: Vec::new() }, AgentView { controller: second, elicitations: Vec::new() }],
            }];
            this.sidebar_order = vec![901, 902];
            this.deferred_connections.clear();
            this.connect(0, 0);
            let previous = this.projects[0].agents[0].connection.as_ref().unwrap().id;
            this.projects[0].agents[0].active_work = true;
            this.projects[0].agents[0].awaiting_response = true;
            this.deferred_connections.push(901);
            this.set_view(WorkspaceView::Conversation(SessionLocation { project_index: 0, agent_index: 0 }), window, cx);
            this.set_archived(0, 0, true, window, cx);
            assert!(!this.deferred_connections.contains(&901));
            let archived = &this.projects[0].agents[0];
            assert!(archived.config.archived);
            assert!(archived.connection.is_none());
            assert!(!archived.active_work && !archived.awaiting_response);
            assert_eq!(archived.messages.len(), 1);
            assert_eq!(archived.snapshot().session_id.as_deref(), Some("archived-harness-session"));
            assert_eq!(archived.config.pending_prompts.len(), 1);
            #[cfg(all(
                feature = "rio-terminal",
                any(target_os = "linux", target_os = "macos")
            ))]
            {
                this.notice = None;
                this.toggle_terminal(901, window, cx);
                assert!(this.notice.is_none(), "archived terminals must not be spawned");
                assert!(!this.terminals.contains_key(&901));
            }
            this.connect(0, 0);
            assert!(this.projects[0].agents[0].connection.is_none(), "archived agents must not reconnect");
            this.events_tx.send(Event::Message {
                agent_id: 901, connection_id: previous,
                value: json!({"id":1,"result":{"protocolVersion":1}}),
            }).unwrap();
            this.poll_events(window, cx);
            assert_eq!(this.projects[0].agents[0].status, Status::Idle);
            assert_eq!(this.projects[0].agents[0].messages.len(), 1);
            this.set_archived(0, 0, false, window, cx);
            let reopened = &mut this.projects[0].agents[0];
            assert_ne!(reopened.connection.as_ref().unwrap().id, previous);
            assert_eq!(reopened.status, Status::Connecting);
            reopened.controller.handle_message(path, &json!({"id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}));
            assert_eq!(reopened.restoring, Some(crate::session::RestoreMode::Load));
            assert_eq!(reopened.session_id.as_deref(), Some("archived-harness-session"));
            assert_eq!(reopened.config.pending_prompts.len(), 1);
            this.set_archived(0, 0, true, window, cx);
        });
    });
}

fn verify_project_archiving(workspace: &Entity<Workspace>, cx: &mut gpui_kit::VisualTestContext) {
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let agent = |id, archived| {
                let mut controller = test_agent(ProtocolVersion::V2);
                controller.config.id = id;
                controller.config.command.clear();
                controller.config.archived = archived;
                AgentView {
                    controller,
                    elicitations: Vec::new(),
                }
            };
            this.projects = vec![
                ProjectView {
                    marker: Default::default(),
                    path: PathBuf::from("/projects/archive"),
                    ssh_host: None,
                    branch: "main".into(),
                    sync_counts: None,
                    agents: vec![agent(801, false), agent(802, false), agent(803, true)],
                },
                ProjectView {
                    marker: Default::default(),
                    path: PathBuf::from("/projects/keep"),
                    ssh_host: None,
                    branch: "main".into(),
                    sync_counts: None,
                    agents: vec![agent(804, false)],
                },
            ];
            this.sidebar_order = vec![801, 802, 803, 804];
            let first = SessionLocation {
                project_index: 0,
                agent_index: 0,
            };
            let other = SessionLocation {
                project_index: 1,
                agent_index: 0,
            };
            this.set_view(WorkspaceView::Conversation(first), window, cx);
            this.archive_project(0, window, cx);
            assert!(
                this.projects[0]
                    .agents
                    .iter()
                    .all(|agent| agent.config.archived)
            );
            assert!(!this.projects[1].agents[0].config.archived);
            assert_eq!(this.view, WorkspaceView::Conversation(other));
            assert_eq!(this.sidebar_results(""), vec![other]);
            let saved: Config =
                serde_json::from_slice(&serde_json::to_vec(&this.config()).unwrap()).unwrap();
            assert!(saved.projects[0].agents.iter().all(|agent| agent.archived));
            assert_eq!(saved.projects[0].agents.len(), 3);

            this.archive_project(0, window, cx);
            assert_eq!(this.view, WorkspaceView::Conversation(other));
            this.set_view(this.view.toggle_archive(), window, cx);
            assert_eq!(this.sidebar_results("").len(), 3);
            this.archive_project(1, window, cx);
            assert_eq!(this.view, WorkspaceView::Archive { return_to: None });
            assert_eq!(this.sidebar_results("").len(), 4);
            this.set_view(this.view.toggle_archive(), window, cx);
            assert_eq!(this.view, WorkspaceView::Empty);
            assert!(this.sidebar_results("").is_empty());
        });
    });
}

fn verify_project_session_sidebar(
    workspace: &Entity<Workspace>,
    cx: &mut gpui_kit::VisualTestContext,
) {
    use gpui_kit::test::TestWindowExt as _;
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let agent = |id, title: &str, archived| {
                let mut controller = test_agent(ProtocolVersion::V2);
                controller.config.id = id;
                controller.config.command.clear();
                controller.config.custom_title = Some(title.into());
                controller.config.archived = archived;
                AgentView {
                    controller,
                    elicitations: Vec::new(),
                }
            };
            this.projects = vec![
                ProjectView {
                    marker: Default::default(),
                    path: PathBuf::from("/projects/first"),
                    ssh_host: None,
                    branch: "main".into(),
                    sync_counts: None,
                    agents: vec![
                        agent(401, "Fix sidebar", false),
                        agent(402, "Sidebar tests", false),
                        agent(403, "Old sidebar", true),
                    ],
                },
                ProjectView {
                    marker: Default::default(),
                    path: PathBuf::from("/projects/second"),
                    ssh_host: Some("remote".into()),
                    branch: "topic".into(),
                    sync_counts: None,
                    agents: vec![
                        agent(404, "Sidebar", false),
                        agent(405, "Archived sidebar", true),
                    ],
                },
            ];
            this.sidebar_order = vec![404, 402, 405, 401, 403];
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 0,
                    agent_index: 0,
                }),
                window,
                cx,
            );
            let ids = |this: &Workspace, query| {
                this.sidebar_results(query)
                    .into_iter()
                    .map(|location| {
                        this.projects[location.project_index].agents[location.agent_index]
                            .config
                            .id
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(ids(this, ""), vec![402, 401, 404]);
            assert_eq!(ids(this, "first"), vec![402, 401, 403]);
            let search = this.sidebar_results("sidebar");
            assert_eq!(search.len(), 5);
            assert_eq!(
                search
                    .iter()
                    .map(|location| location.project_index)
                    .collect::<Vec<_>>(),
                vec![0, 0, 0, 1, 1]
            );
            this.move_agent(401, 404, cx);
            assert_eq!(this.sidebar_order, vec![404, 402, 405, 401, 403]);
            this.move_agent(401, 402, cx);
            assert_eq!(ids(this, ""), vec![401, 402, 404]);
            let view = this.view;
            this.toggle_project(0, cx);
            this.toggle_project(1, cx);
            assert_eq!(this.view, view, "collapsing keeps the conversation open");
            let marker = MarkerOverrides {
                color: Some(ProjectColor::Teal),
                icon: Some(ProjectIcon::Cloud),
            };
            this.projects[1].marker = marker;
            let automatic = this.projects[0].resolved_marker();
            this.move_project(0, 1, cx);
            assert_eq!(this.sidebar_projects(), vec![1, 0]);
            assert_eq!(ids(this, ""), vec![404, 401, 402]);
            assert_eq!(
                this.view, view,
                "reordering preserves the open conversation"
            );
            assert!(this.collapsed_projects.contains(&0));
            assert!(this.collapsed_projects.contains(&1));
            assert_eq!(this.projects[0].agents[0].config.id, 401);
            let saved: Config =
                serde_json::from_slice(&serde_json::to_vec(&this.config()).unwrap()).unwrap();
            assert_eq!(saved.projects[0].path, PathBuf::from("/projects/second"));
            assert_eq!(saved.projects[0].ssh_host.as_deref(), Some("remote"));
            assert_eq!(saved.projects[0].marker, marker);
            assert!(saved.projects[1].marker.is_default());
            assert_eq!(this.projects[0].resolved_marker(), automatic);
            assert_eq!(
                saved.projects[0]
                    .agents
                    .iter()
                    .map(|agent| agent.id)
                    .collect::<Vec<_>>(),
                vec![404, 405]
            );
            assert_eq!(saved.projects[1].path, PathBuf::from("/projects/first"));
            this.move_project(0, 0, cx);
            this.move_project(9, 0, cx);
            assert_eq!(this.sidebar_projects(), vec![1, 0]);
            this.move_project(0, 1, cx);
            assert_eq!(this.sidebar_projects(), vec![0, 1]);
            assert_eq!(ids(this, ""), vec![401, 402, 404]);
            this.set_nested_sidebar(false, cx);
            assert_eq!(ids(this, ""), vec![404, 401, 402]);
            assert_eq!(
                ids(this, "sidebar")[0],
                404,
                "flat search ranks sessions across projects"
            );
            this.move_agent(401, 404, cx);
            assert_eq!(
                ids(this, ""),
                vec![401, 404, 402],
                "flat sessions can reorder across projects"
            );
            assert_eq!(
                this.view, view,
                "switching layouts preserves the conversation"
            );
            assert!(!this.config().nested_sidebar);
            this.set_nested_sidebar(true, cx);
            assert_eq!(ids(this, ""), vec![401, 402, 404]);
            assert_eq!(
                ids(this, "sidebar").len(),
                5,
                "collapsed sessions stay searchable"
            );
            this.toggle_project(0, cx);
            assert!(!this.collapsed_projects.contains(&0));
            assert!(this.collapsed_projects.contains(&1));
            this.set_view(
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 1,
                    agent_index: 0,
                }),
                window,
                cx,
            );
            assert!(
                this.collapsed_projects.is_empty(),
                "selecting a session reveals its project"
            );
            for project in &mut this.projects {
                for agent in &mut project.agents {
                    agent.status = Status::Idle;
                }
            }
            this.sidebar_active_only = true;
            assert!(ids(this, "").is_empty(), "idle sessions have no status");
            for status in [
                Status::Connecting,
                Status::Working,
                Status::Done,
                Status::Error,
            ] {
                this.projects[0].agents[0].status = status;
                this.projects[0].agents[2].status = status;
                assert_eq!(ids(this, ""), vec![401], "status: {status:?}");
                assert_eq!(ids(this, "first"), vec![401, 402, 403]);
                assert_eq!(ids(this, "second"), vec![404, 405]);
            }
            this.projects[0].agents[0].status = Status::Idle;
            this.projects[1].agents[0].elicitations.push(Elicitation {
                request_id: json!(1),
                message: "Needs attention".into(),
                codex_echo: None,
                fields: Vec::new(),
                error: None,
            });
            assert_eq!(ids(this, ""), vec![404], "pending questions show a status");
            let project = &mut this.projects[1];
            project.agents[0].handle_message(
                &project.path,
                &json!({"id":2,"method":"session/request_permission","params":{
                    "sessionId":"session-1",
                    "options":[{"optionId":"allow","name":"Allow"}]
                }}),
            );
            assert_eq!(this.projects[1].agents[0].pending_request_count(), 2);
            this.projects[1].agents[0].elicitations.clear();
            assert_eq!(this.projects[1].agents[0].pending_request_count(), 1);
            assert_eq!(
                ids(this, ""),
                vec![404],
                "pending permission shows a status"
            );
            this.projects[1].agents[0].permissions.clear();
            assert_eq!(this.projects[1].agents[0].pending_request_count(), 0);
            assert!(
                ids(this, "").is_empty(),
                "resolved status leaves active results"
            );
            this.sidebar_active_only = false;
            assert_eq!(ids(this, ""), vec![401, 402, 404]);
            this.sidebar_active_only = true;
            this.set_view(WorkspaceView::Archive { return_to: None }, window, cx);
            assert_eq!(ids(this, ""), vec![403, 405]);
            assert_eq!(ids(this, "first"), vec![401, 402, 403]);
            assert_eq!(ids(this, "second"), vec![404, 405]);
            this.projects[1].agents[0].config.archived = true;
            this.set_view(view, window, cx);
            assert_eq!(
                ids(this, "second"),
                vec![404, 405],
                "projects with only archived sessions remain searchable"
            );
            this.sidebar_active_only = false;
            assert!(ids(this, "missing").is_empty());
            this.sidebar_hidden = false;
            for (agent, number) in this.projects[0].agents.iter_mut().zip([45, 93]) {
                agent.config.pull_requests = vec![crate::session::PullRequestRef {
                    owner: "owner".into(),
                    repo: "project".into(),
                    number,
                }];
            }
            cx.notify();
        });
        for nested in [true, false] {
            workspace.update(cx, |this, cx| this.set_nested_sidebar(nested, cx));
            window.render_frame(cx);
            assert_eq!(
                window.find(("session-pr", 401u64)).label(),
                Some("owner/project #45")
            );
            assert_eq!(
                window.find(("session-pr", 402u64)).label(),
                Some("owner/project #93")
            );
        }
        workspace.update(cx, |this, cx| {
            this.set_nested_sidebar(true, cx);
            for agent in &mut this.projects[0].agents {
                agent.config.pull_requests.clear();
            }
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find(("session-pr", 401u64)).is_none());
    });

    let violet = Some(ProjectColor::Violet);
    let code = Some(ProjectIcon::Code);
    for (keys, color, icon) in [
        ("down right down down enter", violet, None),
        ("down down right down down enter", violet, code),
        ("down right enter", None, code),
        ("down down right enter", None, None),
    ] {
        let header = cx.update(|window, cx| {
            window.render_frame(cx);
            window.find(("project", 0usize)).bounds().center()
        });
        cx.simulate_mouse_down(header, MouseButton::Right, Default::default());
        cx.simulate_mouse_up(header, MouseButton::Right, Default::default());
        cx.run_until_parked();
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cx.update(|_, cx| {
            let this = workspace.read(cx);
            let project = &this.projects[0];
            assert_eq!(project.marker, MarkerOverrides { color, icon });
            let resolved = project.resolved_marker();
            assert_eq!(resolved.color, color.unwrap_or(ProjectColor::Indigo));
            assert_eq!(resolved.icon, icon.unwrap_or(ProjectIcon::Shop));
            assert!(!this.collapsed_projects.contains(&0));
            assert_eq!(this.config().projects[0].marker, project.marker);
        });
    }
}

fn verify_project_agent_picker(
    workspace: &Entity<Workspace>,
    cx: &mut gpui_kit::VisualTestContext,
) {
    let previous = SessionLocation {
        project_index: 0,
        agent_index: 0,
    };
    let available = cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let available = std::mem::replace(
                &mut this.picker.available_agents,
                vec![
                    AgentChoice {
                        name: "First agent".into(),
                        detail: "Test only".into(),
                        command: Vec::new(),
                    },
                    AgentChoice {
                        name: "Test agent".into(),
                        detail: "Test only".into(),
                        command: Vec::new(),
                    },
                ],
            );
            this.set_view(WorkspaceView::Conversation(previous), window, cx);
            this.conversation.composer.update(cx, |input, cx| {
                input.replace_all("Unsent draft", window, cx)
            });
            this.toggle_project(1, cx);
            this.open_picker(PickerStep::Agents { project_index: 1 }, window, cx);
            assert_eq!(this.view.displayed_session(), None);
            assert_eq!(this.view.highlighted_session(), None);
            assert_eq!(this.view.return_to(), Some(previous));
            assert!(
                this.picker
                    .input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
            let ssh_host = this.projects[1].ssh_host.take();
            let terminal_supported = cfg!(all(
                feature = "rio-terminal",
                any(target_os = "linux", target_os = "macos")
            ));
            assert_eq!(this.terminal_picker_available(cx), terminal_supported);
            this.picker
                .input
                .update(cx, |input, cx| input.set_value("terminal", window, cx));
            assert_eq!(this.terminal_picker_available(cx), terminal_supported);
            assert!(this.agent_results(cx).is_empty());
            this.picker
                .input
                .update(cx, |input, cx| input.set_value("test agent", window, cx));
            assert!(!this.terminal_picker_available(cx));
            this.picker
                .input
                .update(cx, |input, cx| input.set_value("", window, cx));
            this.projects[1].ssh_host = Some("test-host".into());
            assert!(!this.terminal_picker_available(cx));
            this.projects[1].ssh_host = ssh_host;
            available
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        assert_eq!(
            workspace.read(cx).view,
            WorkspaceView::NewSession {
                step: PickerStep::Folders,
                return_to: Some(previous),
            }
        );
    });
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(this.view, WorkspaceView::Conversation(previous));
            assert_eq!(
                this.conversation.composer.read(cx).value().as_ref(),
                "Unsent draft"
            );
            assert!(this.composer_focused(window, cx));
            assert!(
                this.collapsed_projects.contains(&1),
                "dismissing the chooser keeps its project collapsed"
            );
            this.open_picker(PickerStep::Agents { project_index: 1 }, window, cx);
            assert_eq!(this.agent_results(cx)[0].name, "First agent");
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("down enter");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            // An empty command exercises session creation without starting a harness.
            assert_eq!(
                this.view,
                WorkspaceView::Conversation(SessionLocation {
                    project_index: 1,
                    agent_index: 2
                })
            );
            assert_eq!(this.projects[0].agents.len(), 3);
            assert_eq!(this.projects[1].agents.len(), 3);
            assert_eq!(this.projects[1].agents[2].name, "Test agent");
            assert!(
                !this.collapsed_projects.contains(&1),
                "a new session expands its project"
            );
            this.set_view(WorkspaceView::Empty, window, cx);
            this.open_picker(PickerStep::Agents { project_index: 0 }, window, cx);
            assert_eq!(this.agent_results(cx)[0].name, "Test agent");
            this.picker
                .input
                .update(cx, |input, cx| input.set_value("agent", window, cx));
            assert_eq!(this.agent_results(cx)[0].name, "First agent");
            this.picker
                .input
                .update(cx, |input, cx| input.set_value("", window, cx));
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(this.projects[0].agents[3].name, "Test agent");
            this.set_view(WorkspaceView::Empty, window, cx);
            this.picker.available_agents[1].command = vec!["different-command".into()];
            this.open_picker(PickerStep::Agents { project_index: 0 }, window, cx);
            assert_eq!(this.agent_results(cx)[0].name, "First agent");
            this.back_from_picker(window, cx);
            assert_eq!(
                this.view,
                WorkspaceView::NewSession {
                    step: PickerStep::Folders,
                    return_to: None,
                }
            );
            this.set_view(WorkspaceView::Empty, window, cx);
            this.picker.available_agents = available;
        })
    });
}

fn verify_pane_resize_grab_areas(
    workspace: &Entity<Workspace>,
    cx: &mut gpui_kit::VisualTestContext,
) {
    use crate::panes::{Direction, Layout, Node};
    use gpui_kit::{MouseMoveEvent, point};

    let original_size = cx.update(|window, _| window.viewport_size());
    cx.simulate_resize(size(px(1200.), px(900.)));
    for direction in [Direction::Right, Direction::Down] {
        for offset in [-2., 2.] {
            cx.update(|window, cx| {
                workspace.update(cx, |this, cx| {
                    this.pane_layout = Layout::default();
                    this.pane_id = 1;
                    this.next_pane_id = 2;
                    this.inactive_panes.clear();
                    this.view = WorkspaceView::Empty;
                    this.diff.visible = false;
                    this.pane_area_bounds.set(Bounds::default());
                    this.pane_bounds.clear();
                    this.pane_bounds.insert(
                        1,
                        std::rc::Rc::new(std::cell::Cell::new(Bounds::new(
                            Default::default(),
                            size(px(1200.), px(900.)),
                        ))),
                    );
                    this.split_pane(direction, window, cx);
                });
            });
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            let start = cx.update(|_, cx| {
                let bounds = workspace.read(cx).pane_bounds[&1].get();
                match direction {
                    Direction::Right => point(bounds.right() + px(offset), bounds.center().y),
                    Direction::Down => point(bounds.center().x, bounds.bottom() + px(offset)),
                }
            });
            // Grab outside the visible one-pixel line, on either side.
            cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
            let mut end = start;
            for distance in [20., 60.] {
                end = match direction {
                    Direction::Right => start + point(px(distance), px(0.)),
                    Direction::Down => start + point(px(0.), px(distance)),
                };
                cx.simulate_event(MouseMoveEvent {
                    position: end,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Default::default(),
                });
                cx.update(|window, cx| {
                    window.draw(cx).clear(cx);
                });
            }
            cx.update(|_, cx| assert!(cx.has_active_drag(), "grab area must start a resize"));
            cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
            cx.update(|window, cx| {
                workspace.update(cx, |this, cx| {
                    let Node::Split { ratio, .. } = &this.pane_layout.root else {
                        panic!("expected the split to remain open");
                    };
                    assert!(*ratio > 0.5, "dragging the grab area must resize the panes: direction={direction:?}, offset={offset}, ratio={ratio}, bounds={:?}, start={start:?}, end={end:?}", this.pane_bounds[&2].get());
                    this.close_pane(window, cx);
                });
            });
        }
    }
    cx.simulate_resize(original_size);
}

fn verify_pane_gestures(workspace: &Entity<Workspace>, cx: &mut gpui_kit::VisualTestContext) {
    use crate::panes::{Direction, Node};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Modifiers, point};

    let original_size = cx.update(|window, _| window.viewport_size());
    cx.simulate_resize(size(px(1500.), px(1000.)));
    let draw = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        })
    };
    draw(cx);
    draw(cx);
    let (left, right) = cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let left = this.pane_id;
            this.split_pane(Direction::Right, window, cx);
            assert_ne!(left, this.pane_id);
            (left, this.pane_id)
        })
    });
    draw(cx);
    verify_pane_keyboard(workspace, left, right, cx);
    cx.simulate_resize(size(px(550.), px(950.)));
    draw(cx);
    draw(cx);
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .pane_scroll
            .set_offset(point(px(-130.), px(0.)))
    });
    draw(cx);
    let viewport = cx.update(|_, cx| {
        let scroll = &workspace.read(cx).pane_scroll;
        assert!(scroll.offset().x < px(0.));
        scroll.bounds()
    });
    let rect = |id, cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| workspace.read(cx).pane_bounds[&id].get())
    };
    let l = rect(left, cx);
    let r = rect(right, cx);
    let drop = point(
        l.center().x.max(viewport.left() + px(10.)),
        l.bottom() - px(12.),
    );
    let alt = Modifiers::alt();
    let from = point(r.center().x.min(viewport.right() - px(10.)), r.center().y);
    cx.simulate_mouse_down(from, MouseButton::Left, alt);
    cx.simulate_mouse_move(drop, MouseButton::Left, alt);
    draw(cx);
    let preview = cx
        .debug_bounds("pane-landing-guide")
        .expect("edge landing guide");
    cx.simulate_mouse_up(drop, MouseButton::Left, alt);
    draw(cx);
    assert_eq!(rect(right, cx), preview);
    cx.update(|_, cx| {
        let this = workspace.read(cx);
        assert_eq!(this.pane_layout.focused, right);
        assert!(matches!(this.view, WorkspaceView::NewSession { .. }));
        assert!(matches!(
            this.pane_layout.root,
            Node::Split {
                direction: Direction::Down,
                ..
            }
        ));
    });
    let from = preview.center();
    let to = from - point(px(0.), px(57.));
    cx.simulate_mouse_down(from, MouseButton::Right, alt);
    cx.simulate_mouse_move(to, MouseButton::Right, alt);
    draw(cx);
    assert!((rect(right, cx).top() - preview.top() + px(57.)).abs() < px(1.));
    cx.simulate_keystrokes("escape");
    cx.simulate_mouse_up(to, MouseButton::Right, alt);
    draw(cx);
    assert_eq!(rect(right, cx), preview);
    cx.simulate_mouse_down(from, MouseButton::Right, alt);
    cx.simulate_mouse_move(to, MouseButton::Right, alt);
    cx.simulate_mouse_up(to, MouseButton::Right, alt);
    draw(cx);
    assert!(rect(right, cx).top() < preview.top() - px(55.));
    let empty = rect(left, cx);
    let background = empty.origin + point(px(24.), px(55.));
    cx.simulate_mouse_down(background, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(background, MouseButton::Right, Default::default());
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("popup-menu").focused(), Some(true));
        assert_eq!(workspace.read(cx).pane_id, left);
    });
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.activate_pane(right, cx);
            this.close_pane(window, cx);
        })
    });
    cx.simulate_resize(original_size);
}

#[cfg(all(
    feature = "rio-terminal",
    any(target_os = "linux", target_os = "macos")
))]
fn verify_terminal_pane_menu(
    workspace: &Entity<Workspace>,
    path: &Path,
    cx: &mut gpui_kit::VisualTestContext,
) {
    use gpui_kit::test::TestWindowExt as _;
    cx.simulate_resize(size(px(1600.), px(1000.)));
    let original = cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.diff.visible = false;
            let project_index = this.ensure_project(path.to_owned(), None);
            this.open_picker(PickerStep::Agents { project_index }, window, cx);
            this.pane_id
        })
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click(("pane-menu", original), cx);
    });
    cx.run_until_parked();
    let split = cx.update(|window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::snapshots(window)
            .iter()
            .find(|element| element.label() == Some("Split Terminal Right") && element.visible())
            .expect("terminal split action")
            .bounds()
            .center()
    });
    cx.simulate_mouse_down(split, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(split, MouseButton::Left, Default::default());
    cx.run_until_parked();
    let (pane, id, session) = cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            let session = this.view.displayed_session().expect("terminal session");
            assert_eq!(this.projects[session.project_index].path, path);
            let config = &this.projects[session.project_index].agents[session.agent_index].config;
            assert!(config.terminal);
            assert_ne!(this.pane_id, original);
            assert!(this.terminal_focused(window, cx));
            (this.pane_id, config.id, session)
        })
    });
    cx.simulate_keystrokes("alt-left");
    assert_eq!(cx.update(|_, cx| workspace.read(cx).pane_id), original);
    cx.simulate_keystrokes("alt-right");
    cx.update(|window, cx| {
        let this = workspace.read(cx);
        assert_eq!(this.pane_layout.root.panes()[1].0, pane);
        assert_eq!(this.view.displayed_session(), Some(session));
        assert!(this.terminal_focused(window, cx));
    });
    cx.simulate_keystrokes("ctrl-w");
    cx.update(|window, cx| {
        let this = workspace.read(cx);
        assert_eq!(this.session_location(id), Some(session));
        assert!(this.terminal_focused(window, cx));
    });
    cx.update(|window, cx| window.click(("pane-close", pane), cx));
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            assert_eq!(this.pane_id, original);
            assert!(this.terminals.contains_key(&id));
            assert_eq!(this.session_location(id), Some(session));
            this.show_session(session, window, cx);
            assert!(this.terminal_focused(window, cx));
            this.set_archived(session.project_index, session.agent_index, true, window, cx);
            assert!(!this.terminals.contains_key(&id));
        })
    });
    cx.update(|window, cx| {
        workspace.update(cx, |this, cx| {
            this.split_pane(crate::panes::Direction::Right, window, cx)
        });
        window.render_frame(cx);
        window.click("picker-new-terminal", cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        let this = workspace.read(cx);
        assert_eq!(this.pane_layout.root.panes().len(), 2);
        let shell = this.view.displayed_session().unwrap();
        assert!(
            this.projects[shell.project_index].agents[shell.agent_index]
                .config
                .terminal
        );
        assert!(this.terminal_focused(window, cx));
    });
}

fn verify_pane_link_menu(workspace: &Entity<Workspace>, cx: &mut gpui_kit::VisualTestContext) {
    use gpui_kit::test::TestWindowExt as _;
    const DESTINATION: &str = "https://example.org/project";
    cx.update(|window, cx| {
        window.replace_root(cx, |window, cx| {
            gpui_kit::base::Root::new(workspace.clone(), window, cx)
        });
        workspace.update(cx, |this, cx| {
            this.diff.visible = false;
            let session = SessionLocation {
                project_index: 0,
                agent_index: 0,
            };
            this.show_session(session, window, cx);
            this.projects[session.project_index].agents[session.agent_index]
                .controller
                .log(Role::Agent, format!("[Project website]({DESTINATION})"));
            cx.notify();
        })
    });
    cx.run_until_parked();
    let link = cx.update(|window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::snapshots(window)
            .iter()
            .find(|item| item.visible() && item.label() == Some("Project website"))
            .expect("link inside the pane")
            .bounds()
            .center()
    });
    cx.simulate_mouse_down(link, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(link, MouseButton::Right, Default::default());
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some(DESTINATION)
    );
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_none());
    });
}

fn verify_pane_keyboard(
    workspace: &Entity<Workspace>,
    left: u64,
    right: u64,
    cx: &mut gpui_kit::VisualTestContext,
) {
    let focused = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| workspace.read(cx).pane_layout.focused)
    };
    let picker = cx.update(|_, cx| workspace.read(cx).picker.input.clone());
    cx.simulate_input("my project");
    cx.simulate_keystrokes("shift-left");
    assert_eq!(cx.update(|_, cx| picker.read(cx).selected_range()), 9..10);
    cx.simulate_keystrokes("alt-h");
    assert_eq!(focused(cx), left);
    cx.simulate_keystrokes("alt-right");
    assert_eq!(focused(cx), right);
    assert!(cx.update(|window, cx| picker.read(cx).focus_handle(cx).is_focused(window)));
    assert_eq!(
        cx.update(|_, cx| picker.read(cx).value().to_string()),
        "my project"
    );
    cx.simulate_keystrokes("ctrl-space h");
    assert_eq!(focused(cx), right);
    let shortcut = Shortcut::FocusPane(crate::panes::PaneSide::Left);
    cx.update(|_, cx| {
        workspace.update(cx, |this, _| {
            this.key_bindings.insert(shortcut.id().into(), "f8".into())
        })
    });
    cx.simulate_keystrokes("alt-left");
    assert_eq!(focused(cx), right);
    cx.simulate_keystrokes("f8");
    assert_eq!(focused(cx), left);
    cx.simulate_keystrokes("alt-l");
    assert_eq!(focused(cx), right);
    cx.update(|_, cx| workspace.update(cx, |this, _| this.key_bindings.remove(shortcut.id())));
}
