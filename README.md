# ryn

A native Rust workspace for interactive Codex, Claude Code and custom CLI sessions on Linux. Each session has its own terminal, working directory and launch environment. Switching sessions keeps the other processes running. Quitting ends running sessions. Saved messages remain available in **Chat history**.

## Run on Fedora KDE

Install Rust with Cargo, a C compiler, pkg-config, `gtk3-devel`, `vte291` and `sqlite-libs`. Connection checks use `timeout` from Fedora’s `coreutils`. The GTK 3 window uses its own title bar, transparent resize margins and no visible decoration border. No global Plasma settings are changed.

```sh
cargo run --locked
cargo run --locked -- ~/repos/my-project
```

On startup, **Home** lists only projects you have added. Select **Add project** to register an existing folder. A folder passed on the command line opens directly if registered, otherwise ryn asks before adding it. Starting ryn inside a repository never registers that folder automatically.

Select a project in Home or the sidebar to open **New chat**. Use the × on a Home row to remove its saved path. Files, active sessions and agent history stay intact.

ryn starts in light mode. In **Settings → General**, choose **Light**, **Dark** or **System**. System follows the desktop color scheme through the Settings portal and falls back to the GTK theme detected at startup. The title bar button switches to an explicit light or dark preference. Open chat terminals update immediately.

Use **Animations** to turn transitions off or pick **Slow**, **Normal** or **Fast**. GTK’s reduced motion preference takes precedence. Appearance and motion are saved in `theme` and `motion` under `$XDG_CONFIG_HOME/ryn` (normally `~/.config/ryn`).

## Agent profiles

Open **Settings → Agent profiles → New profile** or create your first profile from **New chat**. Choose an agent, give the profile a unique name and click **Create profile**. Select **Make default** to change the launcher for future chats. The first profile is the default. The pencil opens editing and removal. Removing the default promotes the next profile.

- **Codex** and **Claude** support local chat history. Use **Default** for your CLI login. Set an optional CLI config folder for a separate account. This sets `CODEX_HOME` or `CLAUDE_CONFIG_DIR` for checks, sign-in and chats.
- Choose **Custom** under **Configuration** to change how Codex or Claude starts while keeping chat capture. ryn adds `--no-daemon` to Codex and `--session-id <uuid>` to Claude.
- Choose **Custom** under **Agent** for another program or wrapper. ryn launches it in a project terminal with the arguments you specify. These sessions have no chat capture. An optional config folder sets `XDG_CONFIG_HOME`.

Select **Start chat** in a project to launch the default profile. The profile button opens the profile list. **Open terminal** launches your local shell. Drag the window title bar, Settings header or blurred background to move the entire window. Escape or a click outside closes Settings and discards unsaved edits.

### Custom configuration

Use a command on ryn’s PATH, an executable in `~/.local/bin` or an absolute path. The executable field takes a single program. Enter flags separately in **Arguments**. Quotes group arguments containing spaces. ryn passes arguments directly, so aliases, shell functions, substitutions and pipes require an explicit shell or a wrapper script.

**Environment file** accepts literal `KEY=value` lines with optional `export`, quotes and comments. Use `unset NAME` to remove an inherited or previously assigned variable. ryn reads the file on each launch without executing it. By default it imports all assignments. Add mappings to import only selected keys. The left field is the target variable and the right field is the file key. Empty or missing mapped values block launch. An optional **Required config file** is checked relative to the config folder.

ryn clears inherited agent login overrides and variables ending in `_API_KEY` before adding the profile environment. Explicit variables and secrets override env file values. The CLI config folder takes precedence over environment overrides. Use only trusted files and commands. The profile environment is available to the launched program, connection checks and login commands.

**+ Variable** saves plain text in `profiles.json`. Use **+ Secret** for keys and tokens. Secret values go to the desktop Secret Service using `/usr/bin/secret-tool` from Fedora’s `libsecret` package. On KDE, enable the Secret Service interface in KDE Wallet or use another compatible provider. ryn stores only a reference for each secret. If the wallet is unavailable, the operation fails without a plaintext fallback. Leave a saved secret blank to keep it. Removing a profile also removes its unshared ryn wallet entries. Existing env files, running sessions, saved chats and CLI logins remain intact.

### Connection status

Opening Agent profiles or clicking refresh starts checks in the background. Default profiles use `codex login status` or `claude auth status --json`. Custom configurations can supply a separate **Connection check** and **Login command**. Both run from your home folder. A custom check should return 0 for success or 1 for sign-in required. Checks time out after eight seconds.

- **Checking** means ryn is preparing or testing the profile.
- **Connected** means the CLI or custom check reported success.
- **Configured** means local setup passed and no connection check was configured. If you supplied a login command, click this status to run it.
- **Needs connection** opens sign-in or explains a setup problem. Return to Profiles to recheck. Sign-in terminals stay out of chat history.
- **Missing executable** means ryn could not find the program. Edit the path or install the CLI.

### Existing CCR profiles

ryn automatically converts saved CCR entries to custom configurations, keeping their names, order and CLI folders. A fresh installation starts empty. The previous settings also work as examples for making a profile manually.

| Agent  | Arguments   | Environment file    | Target ← file key                                                                     | Required config file |
| ------ | ----------- | ------------------- | ------------------------------------------------------------------------------------- | -------------------- |
| Codex  | `-p ccr`    | `~/.config/ccr/env` | `CCR_API_KEY ← ANTHROPIC_API_KEY`                                                     | `ccr.config.toml`    |
| Claude | Leave blank | `~/.config/ccr/env` | `ANTHROPIC_API_KEY ← ANTHROPIC_API_KEY` and `ANTHROPIC_BASE_URL ← ANTHROPIC_BASE_URL` | Leave blank          |

Adjust the paths, arguments and mappings for your setup. Start the router separately. Migrated profiles show **Configured** when their local requirements pass. To verify the router, supply a connection check command.

## Shortcuts

| Shortcut             | Action                        |
| -------------------- | ----------------------------- |
| Ctrl + ,             | Open or close Settings        |
| Ctrl + Shift + H     | Home                          |
| Ctrl + Shift + Y     | Chat history                  |
| Ctrl + Shift + O     | Add project                   |
| Ctrl + Shift + N     | New chat                      |
| Ctrl + Shift + T     | Open terminal                 |
| Ctrl + Shift + W     | Close active session          |
| Ctrl + Shift + C / V | Copy or paste in the terminal |

## Chat history

Start a chat with **Start chat** and look for **Saved to chat history** below the terminal. Open **Chat history** from the sidebar or press **Ctrl + Shift + Y** to read the saved text. **Refresh** reloads the list. Reopen a chat to see newly saved messages. Once the session ends, **Delete copy** removes the conversation from ryn and leaves the agent’s files intact.

ryn keeps a local SQLite database at `$XDG_DATA_HOME/ryn/ryn.db` (normally `~/.local/share/ryn/ryn.db`). Each chat has a project path, profile, provider session ID, timestamps and ordered user and assistant text. The file is created with owner-only permissions (0600). **Messages are stored in plaintext**, including any secrets you paste into a prompt or receive in a reply. Removing a project from Home keeps its history.

The reader uses only this database, so saved messages remain readable if the original session files disappear. To resume with the agent’s full context, use the matching CLI’s resume command in the project terminal while the original session still exists. Agent memories and instructions remain under the agent’s control.

### Database explorer

Open **Settings → Database** to browse the local `ryn.db` file in read-only mode. Choose `chats` or `messages`, search across the table, and use **Previous** and **Next** to move through 25 rows at a time. **Schema** shows the selected table’s SQLite definition. Refresh to see new records.

Double-click a row or select **Inspect row** to read and copy full field values. The table displays local dates and the inspector shows raw timestamps. On a chat, **View messages** filters the messages table by that chat’s ID. Clear the search to see all messages again.

### How capture works

ryn reads structured messages from the initial Codex or Claude session launched by **Start chat**, including custom configurations. It skips shell sessions, terminal scrollback, tool records, attachments and agent memory. It does not import older sessions or follow switches to other sessions inside a CLI. Use **Start chat** for each conversation you want to save.

| CLI         | Source used while saving                                                                                                                        | Memory and instructions                                                                        |
| ----------- | ----------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- |
| Claude Code | ryn supplies a session ID and reads the matching `~/.claude/projects/<project>/<session-id>.jsonl`.                                             | Project memory under `~/.claude/projects/<project>/memory/` and instructions from `CLAUDE.md`. |
| Codex       | ryn uses `--no-daemon` and the child process’s thread lock in Linux `/proc` to identify the exact thread in `~/.codex/thread_history_1.sqlite`. | Optional memories under `~/.codex/memories/` and instructions from `AGENTS.md`.                |

ryn honors `CLAUDE_CONFIG_DIR` and `CODEX_HOME`. Capture requires local session persistence and compatible CLI versions. Codex capture targets the paginated thread store in CLI 0.177.4. A different storage layout or a launcher that hides the Codex process can prevent new messages from being saved.

The project list, theme and `profiles.json` stay in `$XDG_CONFIG_HOME/ryn` (normally `~/.config/ryn`). The first entry is the default. Before this file exists, ryn restores only the previously saved default from `profile`. A fresh installation starts with no profiles. Profile data includes commands, arguments, plain text variables, file paths, mappings and wallet references. Keep credentials out of plain text fields and command arguments.

## Artwork

The Codex profile icon in `assets/codex.png` is OpenAI’s Codex app logo from the OpenAI VS Code extension (26.1215.22330, `codex-app-ga-logo.dfddfb85d7.png`). It identifies the Codex integration.

## Check the build

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Run `cargo test --locked -- --ignored` from a graphical desktop to exercise four concurrent interactive terminals. The test uses local shells in temporary directories and requires no accounts.

## Reusing transitions

The shared motion settings scale the `QUICK` (100 ms), `NORMAL` (180 ms) and `LONG` (260 ms) durations. Use `transitions::stack` for crossfades, `enter` for content changes, `busy` for pending work and `animate` for custom frame callbacks. Use `transitions::slide` to wrap a sidebar and toggle it with `set_reveal_child`. For an overlay, keep a `transitions::Fade` alongside its widget and call `show(true)` or `show(false)`. The second argument to `Fade::new` sets the upward travel in pixels for a centered widget. Pass zero for a plain fade. Both effects respect GTK’s animation preference.

`modal::Modal` provides the blurred backdrop, disables the workspace and restores keyboard focus on close. It captures the background when opened and refreshes it on resize. The terminal continues to run behind the snapshot. Wrap a dialog heading with `Modal::drag_handle` to let it move the parent window. `connect_dismiss` distinguishes a backdrop click from a drag using GTK’s drag threshold.
