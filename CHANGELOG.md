# Changelog

Notable changes to Agentaps are recorded here.

## [Unreleased]

### Added

- See each agent's remaining account quota before its name in the desktop conversation header when its adapter reports it. Hover for usage windows and reset times.

- Open, edit, and save local files from paths in user and agent messages. Jump to referenced lines, reload clean files automatically, and merge individual changes from disk alongside your draft.

- Build and run Agentaps with `nix build` and `nix run`, or enter the development shell with `nix develop`.

- **Auto-advance** is on by default. After you send a reply or mark a turn reviewed, Agentaps focuses the next ready session. Turn it off in **Settings > Behavior** or the pane menu.

- Match each desktop split pane to its sidebar row with a soft tint on the input box or terminal header. An outline shows focus. Choose **Pane color** in the pane menu to customize or reset the color.

- Recognize desktop projects by stable color and icon combinations based on the folder path and SSH host. Right-click a project to customize or reset either choice in the sidebar and conversation headers.

- Lock Remote Control and unpair a saved desktop. If the desktop is offline, you can remove its connection from this browser only.

- Use the down arrow to jump to the bottom of a desktop conversation and follow the latest reply.

- Compact the current conversation from the desktop context menu when the agent supports `/compact`, with progress and completion shown in the conversation.
- Show the Discord server member count beside the invite button on the website.
- Render fenced Mermaid diagrams in desktop conversations and Web Connect. Incomplete diagrams and diagrams that fail to render stay visible as code.
- See active time beside Mobile Access when the desktop sidebar has room. Hover over the clock for totals and tracking status, or select it to open Activity settings and turn tracking off. The timer pauses when the window loses focus or after one minute without input.

- Press Ctrl+T to start a new desktop session. Ctrl+Shift+T toggles the session terminal, and both shortcuts can be changed in Key Bindings.
- Press Ctrl+W to archive the current desktop session. The shortcut can be changed in Key Bindings.
- Focus adjacent panes with Alt+arrows or Alt+H/J/K/L. Open a terminal directly from the project picker.
- Hold Alt and drag a desktop pane to swap it or place it beside another pane. Alt-right-drag resizes its nearest dividers.
- Use pane menu icons to split a view, open a local terminal, or close the pane. The usage guide covers pane commands and drag gestures.
- Track GitHub pull requests linked by each agent in its own sidebar row and session header. Keep the same PRs when the project changes branches, with batched, rate-limited status checks.

### Fixed

- Let Nix package builds run the desktop layout and Linux notification tests in the build sandbox.

- Auto-advance leaves open project pickers alone, skips held panes when waiting, and keeps both panes in use when a reply starts with an attachment. Clicking **Reviewed** now focuses the next result even after a sidebar search.

- Restore document focus before opening WebAuthn prompts so phone unlock works on iOS Safari and Brave.

- Refresh the pairing QR code when the Web Connect address changes. If the phone is on a different site, Remote Control now shows both addresses and where to change the setting.

- Keep your reading position while long desktop replies stream, including replies with large code blocks. Scroll back to the bottom to resume following new text.

- Show inline code in a distinct color and highlight syntax in language-tagged code blocks in desktop conversations on Linux, macOS, and Windows.
- Show pending Codex questions once in the interactive form and keep them in the conversation afterward. Empty text and number inputs no longer repeat their labels as placeholders.
- Count pending tool permission requests in the desktop sidebar's question badge and keep those sessions visible in the Active filter.
- Restore Linux AppImage builds by correcting the launcher's executable permissions during packaging.
- Let Ubuntu 26.04 DEB builds and install checks recover from temporary package mirror errors.
- Let Agentaps start from the Linux development shell when the host's Mesa Vulkan drivers require a newer glibc.
- Keep the bundled Agentaps skill out of chat messages, including when reopening sessions that recorded it as an attachment.
- Prevent the conversation link test from failing intermittently when a copy confirmation overlaps the next link.
- Keep Mermaid sequence diagrams from timing out in desktop development builds.

### Changed

- The desktop agent picker puts your last choice first across projects and restarts. Press Enter to use it again.

- Keep the built-in terminal responsive during heavy shell output with Rio 0.6.0.

- Keep Mermaid rendering tests reliable on busy machines and verify that expired deadlines cancel rendering.

- See Codex and Claude side by side in an expandable desktop screenshot on the redesigned homepage. The site now uses the Huddle logo.
- Group consecutive thoughts under one heading with a count in desktop conversations and Web Connect. Expand the desktop group to read all its thoughts.
- Settings fill the available width. On small windows, choose a section at the top. Back returns focus to the previous control.
- Show folder icons beside project names and label workspace actions with icons in session, pane, and terminal controls. Session menu rows use even spacing. The token count and Reset context have aligned icons and labels.
- Website fallback downloads and release labels point to Agentaps 0.8.0 installers.

## [0.8.0] - 2026-11-30

### Added

- Open an existing session in a right-hand split from its sidebar menu or with Alt+Enter in desktop session search.

- Create a local agent session without changing desktop focus using `agentaps new-session --no-open`, and get its session ID with `--json`.

- Show or hide Agentaps from its tray menu or with `agentaps toggle`, including on Niri. The tray marks completed background sessions until viewed or acknowledged, even with notifications disabled.

- Leave inline comments on lines or ranges in the desktop diff and send them to the selected agent in one prompt with file paths and line numbers.

- Hover over Markdown links in desktop conversations to see their full destinations.

- Right-click links in desktop conversations to copy their addresses, with a confirmation when copied.

- Copy your own messages with the same hover button and copied confirmation as agent replies.

### Fixed

- Clear stale Linux notifications when the notification daemon loses its D-Bus name before replying.

- Keep the session completion indicator visible when ACP v2 agents repeat an idle update.

- Hide projects with no visible sessions when Web Connect is paired with an older desktop and explain how to enable session titles and archives.

- Improve text contrast in bundled desktop themes, including sidebar labels, selected rows, and inline code in conversations.

- Use npm's default cache behavior when launching Codex and Claude ACP adapters, including previously saved default commands.

- Give website preview sidebar icons room at the left edge and make platform buttons jump to downloads.

- Ease between website preview pane layouts while respecting reduced motion.

- Match landing preview layouts, message actions, controls, and animation states to the current app.

- Align website link checks with the shared site-kit version.

- Keep website previews interactive after page navigation, stop background animation work, and support keyboard selection and reduced motion.

- Clarify website claims about agent capabilities, SSH sessions, local diffs, and Linux themes without adding a disclaimer beneath the hero.

- Keep the website hero on screen while the page loads instead of hiding and fading it back in, and switch between website pages without reloading the whole page.

- Reset session titles along with context, preserving the previous titles on the archived conversation.

- Show a download progress bar while Remote Control loads, keep feedback visible until the app is ready, and offer a retry if startup fails.

- Make default Wrangler deploy and preview commands discover the website configuration and upload only built assets.

- Allow Cloudflare branch previews to start with the required Wrangler preview configuration.

- Search all projects and sessions, including archived sessions, regardless of the selected sidebar filter.

- Discover the login shell PATH without requiring `/usr/bin/env`, and run its test without `/bin/sh` so nixpkgs builds no longer need to skip it.

- Run the Linux notification test without a host D-Bus session configuration, removing the need for a nixpkgs source substitution.

### Changed

- Keep the current pane visible while typing or moving through desktop session search results. Press Enter to open a result.

- Support ACP v2 Preview agents, including slash commands advertised when opening or resuming a session.

- Open Web Connect to the desktop's session list with search and Current, Active, and Archived filters. Selecting a session opens its conversation, with a way back to the same list.

- Describe Agentaps on the landing page as a universal GUI for coding harnesses and highlight direct phone connections via Iroh.

- Put a labeled Remote Control button with a phone icon beside the download button on the landing page.

- Align sidebar session status dots at the end of each row with the project new-session button.

- Make the README easier to navigate with a concise quick start, project links, and links to the website documentation.

- Rebuild the website on the shared Cachix site kit, with light and dark themes in the Agentaps palette.

- Show Agentaps features on the website home page with interactive previews of sessions, agents, split panes, diff review, SSH projects, the composer, and Remote Control.

- Serve the website through a Cloudflare Worker that shows GitHub stars and the latest release in the navigation bar and answers Markdown requests from coding agents.

- Add guides for getting started, Web Connect, the session terminal, and building from source to the website, with search and Markdown for coding agents.

- Check the generated website for broken links in CI.

- Website fallback downloads and release labels point to Agentaps 0.7.0 installers.

- Allow publishing dry runs against stable version tags so trusted publishing can be verified before a release becomes public.

## [0.7.0] - 2026-10-29

### Fixed

- Avoid redundant background painting in Rio terminal panes to reduce repaint work while typing and resizing.

- Use an installed monospace font in the Rio terminal at 13 px at default zoom, falling back when a theme requests a missing font such as Adwaita Mono instead of silently rendering proportional text.

### Changed

- Make the Rio terminal reusable by other GPUI applications through the new `gpui-rio` crate, with host-supplied fonts and colors.

- Replace the embedded Ghostty terminal with Rio’s Rust core and GPUI rendering on macOS and Linux, removing the Zig, libc++, and libxml2 terminal requirements and allowing Linux X11 terminals.

- Website fallback downloads and release labels point to Agentaps 0.6.2 installers.

## [0.6.2] - 2026-10-28

### Fixed

- Archiving sessions releases their agent processes, wrapper subprocesses, terminals, and pending reconnects instead of retaining memory until Agentaps restarts. Reopening reconnects to the saved harness session.

### Changed

- Website fallback downloads and release labels point to Agentaps 0.6.1 installers.

## [0.6.1] - 2026-10-21

### Fixed

- Diff watching skips ignored and untracked dependency trees, preserves updates for tracked files, and avoids following directory symlinks to prevent runaway memory use.

- Linux desktop notifications share a single connection and worker, replace repeated alerts for the same session, and release tracking when closed, activated, or dismissed.

- Reduce Linux memory retained after temporary worker allocations by returning free heap tails to the operating system sooner.

- Recover expired local Claude Code logins with browser sign-in and automatic session reconnection, while preserving remote-host guidance for SSH sessions.

- The website header shows the latest release and star count for `cachix/agentaps` in compact dark badges linking to the GitHub release and repository.

### Changed

- Project sidebar + buttons open the shared inline session picker with that project selected instead of a modal dialog.

- Website fallback downloads point to Agentaps 0.6.0, including separate Ubuntu 24.04 and 26.04 installers.

## [0.6.0] - 2026-10-19

### Added

- Local agents can open a fresh session with `agentaps new-session` and receive a bundled `agentaps` skill through ACP prompt context to discover available commands.

- Start standalone local terminal sessions from the project plus menu. Session rows show a coding agent logo or terminal icon before their status.

- Desktop builds provide a separate Ubuntu 26.04 DEB linked against its native libxml2 ABI, with a clean-container installation check and distinct download labels.

- Record voice messages or attach audio files in the desktop composer and send the recording directly to audio-capable ACP agents for transcription and a response. Queued recordings survive restarts.

### Fixed

- Registry release validation includes the Linux audio dependencies required by voice recording.

- Keep both columns visible in Split diffs by wrapping long lines, and retain global keyboard shortcuts after switching to an empty workspace.

- Terminal dependency setup locates its Zig installer inside container-based builds.

- Linux DEB packages accept LLVM's current libc++ runtime package names while retaining support for the older versioned names. CI verifies the documented Ubuntu 24.04 prerequisites and corrected package dependencies in a clean container without Zig.

- Installation guidance lists Zig and terminal build dependencies before Cargo commands, provides terminal-free installs, and explains LLVM runtime setup for Ubuntu 24.04 DEB packages.

- Session replies use the full conversation width, align text and actions with activity labels, and give paragraphs and turns more breathing room.

- Hide the sidebar New button label when the sidebar is narrow so its bottom controls fit.

- Keep composer controls on one row and the terminal toggle clear of context usage by shortening labels and compacting indicators in narrow panes.

### Changed

- Filter sidebar search to Current, Active, or Archived sessions from a filter icon beside search. Active sessions include visible statuses and pending questions.

- Align session icons with project folder icons using the same left margin and padding for both rows.

- New split panes show the new-session chooser inline immediately, with project search ready to type.

- Desktop checkout review uses GPUI Kit 0.7.3 with native-theme-gpui 0.6.1 for selectable diff text, horizontal scrolling in Unified, and inline change highlighting.

- Diff files start collapsed, expand or collapse when their header is clicked, and show colored addition and removal counts after the filename. Expansion choices survive refreshes.

- When audio support is unavailable, hovering Record shows a clickable link to the Codex ACP audio pull request or Claude ACP voice input issue.

- Contributor instructions describe the release trigger, protocol versioning, and trusted publishing configuration checks.

- Trusted publishing setup instructions use the transferred `cachix/agentaps` repository.

- Working and waiting agent status messages no longer show the Escape stop hint.

- Automated crates.io releases use trusted publishing with short-lived GitHub OIDC credentials. Manual dry runs can verify authentication without uploading packages.

- Publishing a stable GitHub release automatically uploads missing crate versions to crates.io from the same tag. Already published versions are skipped for retries, and the workflow supports manual validation without uploads.

- Installation instructions and website fallback downloads point to matching Agentaps 0.5.2 releases on GitHub and crates.io.

## [0.5.2] - 2026-10-08

### Added

- A Ghostty terminal drawer, enabled by default, opens a local shell per session on macOS and Linux Wayland. Toggle it from the bottom-right corner beneath the composer or with configurable Ctrl+T, resize it with a draggable divider, and keep its shell and height when hidden or switching sessions. Colors follow the app theme live. Standard development environments and desktop builds include the terminal dependencies. Shell exit, including Ctrl+D at an empty prompt, closes the drawer and returns focus to the composer; reopening starts a fresh shell at the previous height.

### Fixed

- Installation guidance uses current GitHub releases or source checkouts, explains the crates.io publishing blockers, and lists Ubuntu native build dependencies. Website fallback downloads point to 0.5.1.

- Session scrollbars show a light blue thumb on transparent tracks without a shaded background or border.

- Split panes resize correctly from either side of thin separators.
- Narrow chat panes keep session titles readable by moving project and diff controls onto a second header row.
- Keep the Active session marker readable against sidebar selection colors in light and dark themes.

### Changed

- The selected pane's accent highlight line appears along its bottom edge.

- Desktop builds use the published native-theme-gpui 0.6.0 release, and the shared Web Connect protocol has registry publishing metadata so current Agentaps releases can return to crates.io. Linux CI validates both packages without uploading them.

- Remove the Active and Open text badges from sidebar sessions shown in panes.
- The terminal toggle sits at the bottom-right corner beneath the composer and defaults to Ctrl+T.
- Terminal usage and build requirements live in a dedicated guide, keeping the README concise.

- Empty checkout diffs show a disabled Diff button without +0 and -0 totals.
- Show checkout diff totals in every open chat pane, mark the active pane with an accent line, and distinguish Active and Open sessions in the sidebar.
- Reuse the active checkout’s diff watcher for pane totals instead of rescanning it on the background polling timer.

## [0.5.1] - 2026-10-07

### Fixed

- Reset context keeps the running agent, session identity, name, drafts, and selected model, reasoning effort, permission mode, and plan mode while archiving the previous conversation.

- Git fetch tests work with Git 2.56, which refreshes tracking refs during direct URL pushes.

### Added

- Click a shortcut in Settings > Key bindings and press a new key combination to remap workspace, session selection, composer, and navigation actions. Custom bindings persist across restarts, conflicting combinations are rejected, and defaults can be restored. A keyboard icon identifies the page in the Settings menu.

- When the sidebar is hidden, a button with the sidebar-open icon appears in the bottom-left corner to restore it.
- Keyboard shortcuts for common actions: New Session (Cmd+N / Ctrl+N) starts another session with the current agent and project, New Session in Folder (Cmd+Shift+N / Ctrl+Shift+N) matches the sidebar New button, Settings (Cmd+, / Ctrl+,), Toggle Sidebar (Cmd+B / Ctrl+B), Toggle Diff (Cmd+Shift+D / Ctrl+Shift+D), Search Sessions (Cmd+K / Ctrl+K), and Next or Previous Session (Ctrl+Tab and Ctrl+Shift+Tab, plus Cmd+Shift+] and Cmd+Shift+[ on macOS). Cmd+1 to Cmd+9 (Ctrl+1 to Ctrl+9 elsewhere) jump to the first nine sessions in the sidebar. On macOS, the menu bar gains File, Edit, and Window menus alongside these items, plus Hide (Cmd+H) and Minimize (Cmd+M). Tooltips on the related buttons show their shortcuts.
- The sidebar can be hidden with a button in its bottom bar, Toggle Sidebar in the View menu, or Cmd+B / Ctrl+B, giving the conversation the full window width. The choice is remembered across restarts.

### Changed

- Chat panes fill their available space without an outer frame, with thin separators between split panes.

- Project rows align with the left edge of the session sidebar, with sessions indented beneath them.

- The folder picker opens with Cmd+Shift+N / Ctrl+Shift+N, alongside Cmd+N / Ctrl+N for a new session, instead of Cmd+P / Ctrl+P.
- Desktop notifications include the project name alongside the session title so background sessions are easier to identify.

## [0.5.0] - 2026-10-05

### Added

- Archive all sessions in a project with an Archive project button immediately after its sidebar name, separated from New session at the right edge to reduce accidental clicks. Sessions remain available in the archive for restoration.

- Clone a Git repository from New into a chosen local folder, with a chooser styled like Choose Folder, an editable folder name, progress, cancellation, and the existing agent picker after cloning. Failed or cancelled clones remove their incomplete folder, and existing folders are preserved.

- Edit queued messages with their Edit button or by pressing Up in an empty composer. Editing removes the original from the queue and restores its text and attachments for resubmission.
- Split desktop chats right or down from the session menu into resizable, independent panes. Restore layouts and visible sessions on restart, keep drafts and attachments with their sessions, and review changes in a shared diff panel that follows the active pane. Empty panes keep a compact menu, and the border indicates focus.

- Rename sessions inline by clicking the header title or choosing Rename session in the session menu. Hovering the title reveals an edit box. Custom names are searchable in the sidebar and survive restarts and agent title updates.

- Choose and remember a desktop theme in settings, including light and dark presets ported from FactorSeal and a System option that follows GTK/Qt theme changes on Linux. Chat, activity, controls, and diffs share the selected palette while retaining zoom.

- A settings page, opened from the cog in the bottom left corner, sets the font, text size, send key, desktop notifications, reduced motion, whether thoughts and tool activity start collapsed or expanded, and the default diff layout. It also sets where Codex, Claude, Gemini CLI, OpenCode, and Claude Code are installed, saves custom agent commands for new sessions, changes the Web Connect address, and picks GTK or Qt for the System theme on Linux. Agents show their logos in the header, the agent menu, and the new session picker.

- Paste or drop images into the composer and see images in conversations.
- A **+** menu under the composer attaches files or images to a prompt. Dropped files attach too. Text files are sent with their contents when the agent accepts embedded context, and as links otherwise. Attached file contents echoed back by the agent show as a code block of the first few lines.

### Fixed

- Repository cloning on Windows supports canonicalized destination folders.

- Windows desktop lint checks pass after adding repository cloning.

- Keep repository cloning inputs, destination selection, and progress in their originating split pane without stealing keyboard focus on completion.

- Hide the floating pane menu while choosing a new session.

- Apply desktop send-key and conversation display settings across split panes, and edit queued messages in their originating pane.
- Keep the shared diff populated when switching sessions in the same project, and reveal a session when its pane is showing the new-session picker.

- Grouped project dividers shrink away for long branch names instead of limiting them to a small portion of the header. Full branch names are available on hover.

- The active sidebar hides project headers when all their sessions are archived, matching the previous sidebar.

- Sidebar projects without visible sessions no longer leave extra space below their headers.

- The default Agentaps theme now follows the desktop light/dark scheme with matching light and dark palettes across the conversation, sidebar, controls, and diffs.

- Conversation history comes from harness session replay instead of a duplicate local transcript. Config saves contain only session references and app state, skip unchanged data, and retain prior session references in the archive after context resets or folder moves. An opt-in smoke test verifies history replay after restarting an authenticated harness.
- Web Connect pairs and connects in Safari, which previously could not reach the default Iroh relays.

### Changed

- Factory reset is available in Advanced settings, and the Back icon sits at the bottom of the settings sidebar.

- Session Thought rows show an outline brain icon beside the label, using the selected theme's working activity color.

- Grouped sidebar project headers use subtle inline divider segments around the folder label, with a small gap between projects, making session groups easier to distinguish.

- Sidebar labels clip without an ellipsis. Ungrouped branch labels align to the right edge and make room for actions on hover.

- Ungrouped sidebar sessions show their Git branch at the end of the row, with the project path available in its tooltip.

- Grouped session dots and idle titles align with the visible edge of the folder caret.

- Grouped sidebar sessions start at the left padding, with no extra indentation for titles or status dots.

- Sidebar branch labels are smaller and softer, Git counts sit beside them so project names align, and session titles reserve space for archive and sync actions.

- Sidebar project and session rows share compact spacing, aligned controls, and consistent hover states. Selected sessions stay highlighted on hover, and project names stand out from session titles.

- Settings > Interface can turn off grouping sessions by project for a flat sidebar. The choice is remembered, and resetting settings restores the nested view.

- Drag project headers up or down to reorder whole sidebar groups. The order survives restarts and is shared by active sessions, search, and archives.

- Click a project name or its disclosure arrow to collapse or expand its sidebar sessions. Selecting a session or starting a new one reveals its project automatically.

- Sidebar rows use tighter vertical spacing and slightly smaller text, and sessions without a status badge no longer reserve space before their titles.

- Each project’s + button opens an agent chooser dialog for that folder, keeping split-pane conversations visible and returning directly to the originating pane when dismissed.

- The desktop sidebar groups sessions beneath project folders, with session titles, folder-level branch and Git sync controls, and a new-session action for each folder. Search and archived sessions retain the same grouping.

- The main website download button shows the latest Agentaps release version.

- The website calls browser access Remote Control and retains the GitHub stars count and latest release version.

- The website keeps the original dark blue palette in a refreshed layout with a centered hero, install and quickstart panels, a full desktop screenshot, and clearer agent and Remote Control sections.

- Desktop theme conversion uses the upstream native-theme-gpui connector pinned to its GPUI Kit 0.7 revision, while retaining live GTK/Qt detection, saved theme choices, and zoom.

- Linux builds and packages now require GTK 4.10 or later and Qt 6 Widgets for native desktop theming; Linux desktop CI now builds on Ubuntu 24.04.

- Context usage beneath the composer includes a progress bar that turns from green to amber at 60% and red at 85%, with token counts and Reset context still available.

- Thought messages use a compact disclosure row like completed activity, stay collapsed by default, and expand to show selectable Markdown when clicked.

- The README and website share one updated desktop screenshot showing the current conversation layout and agent controls.

- The website links directly to the Agentaps 0.4.0 desktop installers and shows the latest release version.

## [0.4.0] - 2026-09-30

### Added

- Pull requests and main branch changes run formatting, strict lint checks, and desktop tests on Linux, macOS, and Windows, plus browser protection tests and a complete WASM website build.
- CI checks that the devenv shell starts on Linux and macOS.
- A View menu offers Zoom In, Zoom Out, and Reset Zoom (Cmd+=, Cmd+-, Cmd+0 on macOS, Ctrl on other platforms) to enlarge or shrink the app font size, remembered across restarts.
- `agentaps --version` prints the installed version without opening the desktop app.
- A Mode button at the bottom left of the composer shows the agent's current mode and switches between the modes the agent offers, such as Claude's Manual, Accept edits, Plan, and Auto. It is hidden for agents that report no modes.
- A Plan toggle next to the Mode button switches planning on and off for agents that offer it separately from their modes, such as Codex.

### Fixed

- File-search regression checks accept native path separators on Windows.
- Session archive and restore buttons stay vertically centered in the sidebar.
- Informational notices, including Git sync confirmations, use a soft blue style, while errors stay red. All notices have a dismiss button.
- Windows saves sessions in its platform configuration directory without requiring `HOME`; existing configurations remain available through migration.
- Saving conversation history no longer blocks the UI on serialization or disk writes, coalesces waiting saves, and backs off after storage errors.
- Restored zoom now scales markdown code blocks, keeps multiline composers within the available space, and leaves other notices and save errors visible.
- Zoom In, Zoom Out, and Reset Zoom now reach the workspace regardless of which element has focus, and each zoom change shows a notice with the new percentage that hides itself after a second and a half.
- Zooming now visibly resizes the UI. The zoom level is written to the UI theme, whose font size the window applies on every frame; writing the window's rem size directly was overwritten before the next paint. Code text in the composer scales along.
- The Send and Stop buttons stay vertically centered in the message composer.
- Web Connect on phones no longer freezes on the first tap, so mobile browsers can type a passphrase and pair with the desktop again.
- Diff review and sidebar line counts exclude untracked files, so an otherwise unchanged checkout shows no diff.
- `devenv shell` evaluates on macOS again. The Linux-only graphics libraries (wayland, libxkbcommon, libxcb, vulkan-loader, fontconfig, freetype) are now installed only on Linux.
- Claude ACP sessions retry once when another Claude Code process temporarily blocks OAuth token refresh.
- Diff loading now uses a toolbar spinner without shifting the diff view.
- Split diffs keep both code panes aligned around a vertical divider.
- Sidebar upstream counts refresh when an agent finishes, so successful pushes do not appear to need pushing again.

### Changed

- Regression checks cover session draft and cursor preservation, zoom restoration, and Web Connect commands reaching the intended session while another is displayed.
- Desktop sessions use a UI-independent controller with common ACP updates; workspace components own their related state, and browser protection, transport, actions, and rendering live in separate modules.
- Session headers show the full project path beside Diff instead of the Git branch. Selecting the path lets you move the session to another folder and reconnect the agent there with fresh context while keeping earlier messages visible.
- Sidebar sessions show Git upstream counts in the agent status position when the agent has no active status.
- Diff review opens beside the conversation with one compact row for the comparison and change totals, keeping chat and its composer available.
- The message composer grows with pasted or typed multiline text up to most of the window height, then scrolls within the composer.
- The conversation and composer sit in a centered, width-limited column. The composer has an inline Send or Stop button, and model, effort, and context usage (with Reset) moved beneath it. The header is a single row with the project and branch, and a session menu for reset, new agent session, and archive. Agent reply actions (Copy, Fork from here) appear under the reply on hover.
- The README shows a recent desktop conversation and task activity screenshot.
- The website's direct download links and release label now show Agentaps 0.3.1.

## [0.3.1] - 2026-09-29

### Added

- The desktop header shows agent-supplied session titles after the context and Reset control and on session hover, retaining them across restarts.

### Changed

- Agentaps no longer scans folders under your home directory at startup. The new session picker offers a native folder chooser, recent projects, and manually entered local or SSH paths.
- Desktop header controls show reasoning effort and context usage without their text prefixes.
- Context usage and Reset now share one control in the desktop conversation header.
- The website shows Agentaps 0.3.0 and links directly to its public desktop installers.
- The README now leads with installation and everyday use, with detailed Web Connect and deployment instructions in separate guides.
- The README and website now show the same desktop screenshot.

### Fixed

- Local Claude ACP sessions use the installed Claude Code CLI and its configured authentication outside NixOS.
- Agents installed in user paths such as Homebrew, `~/.local/bin`, or Nix profiles are found when Agentaps is opened from the Dock, Finder, or a desktop launcher.

## [0.3.0] - 2026-09-28

### Documentation

- Included the bundled Lucide icon license in source and Web Connect builds.
- Explained Web Connect's encrypted peer-to-peer Iroh connection in the website features.
- Documented the GitHub app connection and build results for Cloudflare Pages deployments.
- Documented the production site deployment and custom domain setup.
- Added a guide for reviewing desktop build candidates and preparing a release.
- Updated the README and website tagline to explain local and SSH harness use through ACP and secure web access.
- Updated the README screenshot to show the current session interface.
- Added a tagline that captures Agentaps' direction across work environments.

### Added

- Agent tasks interrupted by shutdown automatically continue after their session restores, before queued prompts run.
- Sidebar upstream commit counts stay visible, while hovering hides the branch name and reveals a Push or Pull action when the branch can sync safely; diverged branches explain that they need manual resolution.
- Each desktop platform button links directly to its own preview download.
- The website shows the preview build date and status below the desktop download buttons.
- The website links to the current desktop build candidates with their sign-in and expiration limits clearly labeled.
- The website shows a larger linked GitHub stars badge beside the logo, including on phones.
- Local and SSH agent sidebar rows show compact green up and red down commit counts at the right edge, refreshed periodically from the upstream remote.
- Website updates on GitHub `main` deploy through Cloudflare Pages.
- Candidate desktop builds for Linux, Apple Silicon macOS, and Windows can be downloaded from GitHub Actions before a release, and the development environment includes their packaging tool.
- Version tags prepare a draft release with verified desktop packages for review before publishing.
- Windows candidate builds validate that installed batch commands can be launched.
- The website now has a landing page with desktop download availability and an entry point to Web Connect.
- Desktop mobile pairing lists linked browsers and lets you revoke each new pairing individually; older shared-token pairings can be revoked together.
- Agent replies offer a fork icon at the top right of each reply that starts a separate session from that point and carries the active conversation into its first prompt.
- Agent replies offer a copy button below the fork icon that matches its size and briefly shows a checkmark after copying the reply text.
- Starting a message with `!` asks the agent to run the exact shell command and shows `shell` inside the composer.
- Diff buttons show live added and removed line counts without loading the full diff while closed.
- The browser can start a new local or SSH agent session from its agents page.
- The browser lists saved desktop pairings so you can choose which one to unlock or pair another desktop.
- The browser can open its camera to scan the desktop pairing QR code directly on the site.
- Typing `@` in a prompt offers fuzzy file path completion from the current project, including SSH projects.
- A browser preview can view active sessions and send prompts, stop turns, and answer ACP permission requests through an encrypted Iroh connection.
- Projects on SSH servers can run ACP agents remotely while conversations stay in Agentaps.
- Search fields show a clear button while typing, and Escape clears the current search.
- Session headers let you choose from models offered by the connected agent.
- Session headers let you start a new session with another coding agent in the same project.
- Sessions let you choose reasoning effort when the connected agent offers that setting.

### Changed

- Each agent session keeps its own chat draft, cursor, and undo history when switching sessions.
- Desktop and Web Connect use GPUI Kit 0.7 instead of the GPUI CE forks. Web Connect embeds its UI icons so they remain available without extra site assets, and its WASM build shares one reqwest version with Iroh.
- Automatic reviews no longer appear in agent conversation activity.
- Sidebar branch names align to the right edge of each session row.
- Compact sidebar upstream counts appear before project names beside agent status dots, and zero count directions are hidden.
- Idle agents leave their sidebar status slot blank so project names stay aligned, and completed agents use a brighter green dot.
- The website hero starts directly with its main headline.
- Opening a file in diff review expands its changes beneath the file row while the file list stays visible.
- The desktop download button matching the visitor's platform is highlighted.
- Desktop download buttons are larger, and the preview note now shows only the September 28 build date.
- Desktop build candidates use installable packages for Linux and Windows, with the macOS app distributed in a DMG.
- The website pairs the Agentaps desktop screenshot with the mobile preview.
- Desktop downloads are limited to Apple Silicon Macs; Intel Mac builds are not offered.
- Mobile pairing shows linked clients below the QR code at every window width.
- The development environment can build the browser site, and a command publishes it to Cloudflare Pages.
- `@` completion includes folders and shows a folder icon beside them.
- Desktop platform downloads now appear in the opening section, with availability shown there instead of in a separate section.
- New sessions accept a first message while connecting and send it when the agent is ready. Cached npx adapters can start without a package freshness check.
- Running tool activity uses the same status dot as a working agent.
- The website presents Agentaps as a Rust and Apache-2.0 universal UI for ACP-compatible coding harnesses, highlights Linux, macOS, and Windows, and links to source build instructions while installers are unavailable.
- The website logo uses horizontal strokes, and the landing page colors match the desktop app.
- Desktop mobile access offers a provider choice when the SecretSpec default is unavailable and shows how to configure one permanently.
- Archive and Mobile controls sit together as icon buttons in the desktop sidebar.
- The Stop agent control uses a stop-recording icon and matches the conversation action buttons.
- The browser agents page uses New in place of Lock and hides the Connected label when the session is healthy.
- The browser opens with a compact saved desktop chooser, and saved desktops can be renamed.
- Desktop mobile pairing shows a large QR code across the main window for easier phone scanning.
- Mobile pairing uses a one time link and saves an encrypted connection in the phone browser, protected by a passphrase or a compatible phone passkey. Unlocking opens the session without another Connect step.
- Desktop pairing links point to `agentaps.dev` by default.
- Mobile access stores its Iroh identity and pairing token in the user-global SecretSpec provider and gives setup guidance when none is configured.
- Conversation headers keep agent settings and Reset context on the left, project and Diff on the right, and stay compact in narrow windows.
- Dragging an agent in the sidebar shows a horizontal line at its drop position.
- Tool activity highlights the current step, groups completed steps, and describes checks and tests in plain language.

### Fixed

- Agent rows keep upstream commit counts visible while agents are working or done.
- Sidebar Git counts begin refreshing when the app opens.
- Reset context is hidden when a session's context usage is unknown or zero.
- Mobile access keeps the session sidebar visible and shows progress while SecretSpec loads credentials and the connection starts.
- The macOS desktop package includes an icon format its app bundler accepts.
- Landing page style updates avoid stale browser CSS that could make the product screenshot fill the screen.
- The landing page keeps its text, desktop availability, and device preview visible on narrow phones.
- Cloudflare Pages can build the website without system package installation privileges.
- Windows desktop builds find and launch installed agent commands with executable extensions.
- Native macOS and Windows builds use the current GPUI asset registry for menu icons.
- The visible saved session connects before other sessions on startup, and connection replies are handled sooner.
- File path completion adds a space and closes its suggestion menu.
- Finger swipes scroll browser conversations, and phone keyboards can type into the browser chat composer while the page adjusts to the keyboard.
- The browser conversation is easier to read on phones, with distinct message roles, formatted replies, a visible composer, and automatic scrolling to new replies when already at the bottom.
- Mobile pairing keeps its Iroh connection open until the browser receives the reply and reports desktop connection errors in logs.
- The browser preview falls back to WebGL2 when WebGPU cannot initialize.
- Diff review opens promptly and shows loading progress while checkout changes are read.

## [0.2.1] - 2026-09-25

### Changed

- Diff review opens with a file summary and lets you inspect one file at a time.

### Fixed

- Branch labels work without the Git executable installed.

## [0.2.0] - 2026-09-25

### Changed

- Diff views refresh automatically as checkout changes arrive.
- Prepared diff rows in the background to keep large changesets responsive.
- Switched to GPUI CE and its component library for improved Markdown rendering and streaming updates.
- Made folder search responsive while creating sessions by matching paths in the background and reusing results between renders.

### Added

- View each agent's checkout changes against HEAD in unified or split diff layouts, including untracked files.
- Recall earlier prompts with Up and Down in the chat composer, including queued prompts and drafts.
- Rank session search results by relevance and switch to the selected session as the search changes or Up and Down are pressed.
- Stop a working agent with Escape, the same as clicking Stop.

### Fixed

- Diff views fill the available panel height so large changesets scroll correctly.
- Sidebar rendering passes strict lint checks.
- Escape reliably stops a working agent while the chat input is focused.

### Documentation

- Added this changelog and instructions for keeping it up to date.

## [0.1.0] - 2026-09-25

### Added

- Released the first Agentaps desktop client on crates.io under the Apache-2.0 license.
- Added project sessions with saved chat history, agent reconnection, session archiving, and sidebar controls.
- Added discovery for Codex, Claude, Gemini CLI, and OpenCode, plus custom ACP commands and support for ACP v1 and v2 agents.
- Added chat controls for queued messages, stopping turns, resetting agent context, and completing agent slash commands.
- Added ACP form questions with answer, decline, and cancel actions.

[Unreleased]: https://github.com/cachix/agentaps/compare/v0.8.0...HEAD
[0.8.0]: https://github.com/cachix/agentaps/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/cachix/agentaps/compare/v0.6.2...v0.7.0
[0.6.2]: https://github.com/cachix/agentaps/compare/v0.6.1...v0.6.2
[0.6.1]: https://github.com/cachix/agentaps/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/cachix/agentaps/compare/v0.5.2...v0.6.0
[0.5.2]: https://github.com/domenkozar/agentaps/compare/v0.5.1...v0.5.2
[0.5.1]: https://github.com/domenkozar/agentaps/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/domenkozar/agentaps/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/domenkozar/agentaps/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/domenkozar/agentaps/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/domenkozar/agentaps/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/domenkozar/agentaps/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/domenkozar/agentaps/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/domenkozar/agentaps/tree/v0.1.0
