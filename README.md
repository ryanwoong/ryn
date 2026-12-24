# ryn

A Rust workspace for Codex, Claude Code, OpenAI-compatible model servers and custom CLI sessions on Linux. Each project can have its own profiles, model and working directory. Switching sessions keeps the other processes running. Quitting ends running sessions. Saved chats stay under their project in the sidebar across restarts until you archive them.

## Run on Fedora KDE

Install Rust with Cargo, a C compiler, pkg-config, `openssl-devel`, `gtk3-devel`, `vte291` and `sqlite-libs`. Connection checks use `timeout` from Fedora’s `coreutils`. The GTK 3 window uses its own title bar, transparent resize margins and no visible decoration border. No global Plasma settings are changed.

```sh
cargo run --locked
cargo run --locked -- ~/repos/my-project
```

On startup, **Home** lists only projects you have added. Press **Ctrl + Shift + H** to return to Home. Select **Add project** to register an existing folder. Passing a folder on the command line focuses its **+** button on Home. If the folder isn’t registered, ryn asks before adding it. Starting ryn inside a repository never registers that folder automatically.

Click a project folder in Home or the sidebar to collapse or expand its sidebar list of chats and terminals. Your current session stays open. Click a session to switch to it, or click **+** beside a project to choose **Open terminal** or start a chat with an allowed agent profile. If the project overrides its default profile’s model, choose **Project default** to use that model. The sidebar **+** appears on hover. Use the × on a Home row to remove its saved path. Files, active sessions and agent history stay intact.

Click the project's name at the top of the window to open its menu: open a terminal, start a chat, see its worktrees and history, or change its defaults. Drag the sidebar's right edge to make it wider. ryn keeps the width you choose. Double-click the edge to go back to the narrowest width.

Confirmations, approvals, alerts, editors and file pickers open inside the main window. Click the blurred area to dismiss the topmost dialog. If an editor or Settings has unsaved changes, choose **Keep editing** or **Discard changes**. Clicking outside that confirmation keeps your draft.

In a picker, use **Ctrl + L** to enter a path, **Ctrl + F** to filter the current folder, **Ctrl + H** to show hidden items and **Alt + ↑** to go up a directory. Double-click a folder to open it. Select a folder once to choose it, or leave the selection empty to use the current folder. Press **Esc** to cancel.

ryn starts in light mode. In **Settings → General**, choose **Light**, **Dark** or **System**. System follows the desktop color scheme through the Settings portal and falls back to the GTK theme detected at startup. The title bar button switches to an explicit light or dark preference. Open chat terminals update immediately.

Use **Animations** to turn transitions off or pick **Slow**, **Normal** or **Fast**. GTK’s reduced motion preference takes precedence. Appearance and motion are saved in `theme` and `motion` under `$XDG_CONFIG_HOME/ryn` (normally `~/.config/ryn`).

## Orchestrator and Ryn Native

Terminal chats remain the default for CLI profiles. Managed chats use a Ryn composer and can receive work from the orchestrator. Either kind can run independently. There is no orchestration process running while idle.

A **provider** stores a model service’s connection details. An **agent profile** defines how you run a chat, including the model, instructions and tools. For example, two Ryn Native profiles can use the same Strata provider with different models. Claude Code and Codex profiles use the installed CLI and its sign-in.

### Set up a local model

1. Start Strata or another OpenAI-compatible server yourself. In **Settings → Agents**, choose **Providers → Add provider**, enter a name and base URL such as `http://127.0.0.1:8080/v1`, and save. HTTP works on localhost, loopback addresses and private IPv4 addresses (`10.x.x.x`, `172.16.x.x` through `172.31.x.x`, and `192.168.x.x`). Use HTTP only on trusted networks because it sends prompts and keys unencrypted. Other hosts require HTTPS. Optional bearer keys use Secret Service.
2. To check the connection, open the saved provider and click **Test connection and list models**. Ryn lists model IDs and any context, input and output token limits the server reports.
3. In **Agents → Agent profiles → Add profile**, choose **Ryn Native**, select the saved provider and choose a model from the **Model** dropdown. Ryn selects the model automatically if the provider offers only one. You can also choose **Add provider** inside the profile editor. Saving the connection selects it and keeps your draft open. Under **Generation and external tools**, **Test instructions and tools** sends one synthetic Chat Completions request. It checks whether the model follows the system instruction and produces the requested tool arguments. No tool is executed.
4. Enter the profile instructions, choose streaming and any generation overrides your endpoint supports, then save. Use a model with function calling for orchestration. Temperature, reasoning effort and output limits are optional. Blank fields and zero output limit use provider defaults.

Ryn Native uses `POST /chat/completions`, with JSON or server-sent event responses. A project assistant can read files, list directories and request writes to regular files under its project root. The built-in file tools reject symlinks, hard links and paths outside that root. Reads return up to 2,000 numbered lines at a time, and the assistant pages through longer files by line. Writes replace the entire file. Use a coding CLI or a trusted tool server for running tests and shell commands.

### Coordinate projects

In **Workspace → Projects**, pick a registered folder and set its default profile, optional model and instructions. You can limit allowed profiles, disable project memory or exclude the folder from the orchestrator. Explicit profile choices use that profile’s own model unless a model is explicitly requested. Otherwise the project default takes priority over the first global profile. Saved references follow profile renames. If a selected profile is removed, choose a replacement.

Open **Orchestrator** at the top of the sidebar for the main chat. It is always available, even before adding a project. Create a profile there if needed. The chat uses your global default unless you select a profile and optional model in **Settings → Workspace → Orchestrator**. You can also work directly in project chats without using the orchestrator. For example, ask “Use Claude CCR in Website to review the navbar. Use the default profile in Backend to check the login flow.” Review each requested action. Open any worker from **Tasks** or the sidebar, interrupt a running turn with **Stop**, or send your own message when the chat is idle. **Enter** sends and **Shift + Enter** adds a line. Select a saved conversation under its project to continue it.

The main conversation persists across restarts. Use the controls below the text area in any managed chat to choose a profile, model and reasoning effort. The check marks your current selection. Changing profiles keeps your draft and uses the new profile’s model and effort. Choosing a different model resets effort to its default. Project chat selections stay with that conversation. **Manage profiles…** opens profile settings.

Claude Code and Codex project chats also have an approval mode picker beside effort. It sets how much the agent may do before it asks you. Each mode has its own icon, and the change applies from your next message without starting a new session.

- **Claude Code:** **Ask first**, **Accept edits**, **Plan**, **Auto**, **Don’t ask** or **Bypass permissions**. Ryn passes the mode with `--permission-mode`. In **Plan**, Claude shows its plan in the approval dialog. Approving it starts the work, and the chat returns to the profile’s mode, or **Ask first** if the profile has none. **Auto** is unavailable for models that don’t support it.
- **Codex:** **Read only**, **Auto** or **Full access**. These set the Codex sandbox and approval policy, like Codex’s own `/approvals`.
- **CLI default** uses the CLI’s own settings. For Claude, the menu shows which mode that is when the CLI reports it.

**Bypass permissions** and **Full access** run tools without asking. They appear in red and ask for confirmation before you switch to them. Delegated chats can’t use them and fall back to the CLI default. The orchestrator stays read-only and has no picker. Ryn’s own tool permissions apply in every mode. Anything a mode doesn’t approve on its own still comes to Ryn’s approval dialog.

Ryn Native requests `GET /models` from the saved base URL when you select a provider in the profile editor or open a chat. Discovery sends no prompts or project files. Open the model picker to see reported token limits. Use **Refresh models** in the picker to check again. OpenAI-compatible servers can return just model IDs. Ryn leaves missing limits unknown and keeps your generation settings and workspace context budgets unchanged.

Replies show the model’s thinking above the answer when the model shares it. It opens while the model thinks and folds to **Thought for 12s** when the answer starts; click it to read the reasoning and the tool steps taken. Thinking is saved with each reply. Ryn Native reads `reasoning_content` or `reasoning` from the server, or `<think>` tags in the reply. Claude Code shares its thinking blocks and Codex shares reasoning summaries; raw reasoning appears only from models that send it.

Point at a saved message to show its icons. The copy icon copies the message as written, and code blocks have their own copy icon. On a message you sent, the pencil opens it for editing in place. **Enter** sends, **Shift + Enter** adds a line and **Esc** cancels. Sending an edit starts the conversation again from that message. The earlier version stays: use **‹ 2 / 3 ›** under the message to switch between versions, each with the replies that followed it. A later message edited inside one version keeps its own versions there. An edit starts a new agent session with the recent messages before it, within the same limit as a profile switch. Switching back continues that version’s Claude or Codex session if the chat still uses the same profile and model. Files an agent changed in a version stay changed when you switch away. Editing and switching wait until the current turn ends.

During a turn, Ryn Native keeps the request within the model’s reported context window, using the token counts the server returns. If the server reports no window, Ryn assumes 32,768 tokens. Each tool result is capped at a quarter of the window, and long results keep their start and end. When the request nears the window, older tool results are cleared and the latest three are kept. If the turn reaches its tool round limit or still doesn’t fit, Ryn asks the model to answer from what it has gathered, without more tools.

Codex and Claude report their models and supported effort levels through the installed CLI. Ryn looks up defaults when you open a managed chat with a standard CLI profile. Opening the selector can run a custom CLI. If a server omits effort information, the menu offers common values and manual entry. Use only values the server supports. Choose **Provider default** to omit the effort override.

On a switch, the next request sends bounded recent history, relevant enabled memories and task context to the selected provider. Provider-specific internal state stays with the original harness. The transcript loads 40 messages at a time. Clearing it removes its summaries, while saved memories, worker chats and CLI history remain. Automatic reports are opt-in and use additional model turns. Monitoring uses completion events. **Usage & diagnostics** shows per-profile and model counts from responses that include usage.

### Skills and commands

In a managed chat or the orchestrator, type `/` at the start of a message to search commands. Use ↑ and ↓ to select, Tab or Enter to insert, then add arguments and send. Click a row to insert it or press Esc to dismiss the list. For example, try `/code-review focus on error handling` if you have a skill by that name. When several sources match, select the intended row. Ryn checks availability again before dispatch.

- `/ryn:skills`, `/ryn:memory`, `/ryn:context` and `/ryn:model` open settings locally. Interactive terminals retain the CLI’s own shortcuts.
- For Codex, Ryn queries the profile’s app-server for enabled skills in the working directory and sends a skill reference with its exact path. A leading `$name` also works. For Claude Code, Ryn asks the profile’s streaming CLI for available commands and passes the slash command as a separate text block after any saved context. Discovery can launch the configured CLI in the selected project. Only use trusted profiles and projects.
- Each chat lists only its own agent’s skills. Claude Code and Codex chats show what that CLI reports, so a Codex skill never appears in a Claude chat and vice versa. Ryn Native chats show Ryn’s portable skills.
- **Settings → Workspace → Skills** lists Ryn’s portable skills by default. Pick a profile and location to see what that chat can use. **Inspect** shows portable instructions or the CLI’s command description. Unchecking a row hides that source from Ryn’s explicit commands. This does not change CLI settings, automatic skill use or terminal behaviour. **Add directory** takes a parent folder containing skill folders for Ryn Native. Removing a directory leaves files intact.
- For Ryn Native, Ryn looks for portable `<name>/SKILL.md` files under its config directory’s `skills/`, project `.ryn/skills/` and your additional directories. Portable scanning skips links, files over 64 KiB and malformed YAML. It checks up to four directory levels and keeps up to 1,000 entries.
- A portable invocation sends the Markdown body as user content to the active model. Ryn substitutes `$ARGUMENTS` or appends your text. Supporting files stay on disk. Ryn does not run shell substitutions, load hooks or grant permissions from a skill. Skills with unsupported frontmatter or recognized provider-specific expansion are marked unavailable. Review files before sending them to a remote provider.

To delegate a skill, ask the orchestrator to use it by name in a project and optionally specify the profile. For example, “Use Claude in Website to run /review on the navbar.” The orchestrator can call `ryn_list_skills` with a project, optional profile, model and name query. The results contain names, descriptions, sources and IDs. It can pass `skill`, an optional `skill_id` to select a source, and `message` as the arguments to `ryn_create_chat` or `ryn_send`. Ryn resolves the selection in the worker’s project. Local settings commands and Claude built-ins are excluded from delegation.

**Discover project skills** and **Delegate skills** ask by default under **Tool permissions**. Both the orchestrator and target profile must permit the action. Starting work or sending a follow-up also checks the corresponding chat permission. An explicit denial takes precedence. Project privacy and allowed profiles still apply.

### Instructions, memory and tools

- **Workspace → Instructions** previews the global draft with saved profile and role or project instructions. The estimate excludes live context and the CLI’s own instructions. Codex receives developer instructions. Claude Code appends instructions. Ryn Native assembles a system message. Avoid secrets in prompts, which are stored in plaintext and may be passed as CLI arguments.
- **Workspace → Memory** lists saved notes. Choose **Add memory** to create one, or open a note to edit, pin, disable, delete or inspect its source. Global notes can reach all memory-enabled chats. Project notes stay within the project. Orchestrator notes stay in the main conversation. Summaries are editable extracts of 12 messages, specific to the conversation. They require no additional model requests. History search builds a SQLite FTS5 index on demand per chat, with substring search when FTS5 is unavailable.
- **Workspace → Context** controls memory, excerpts, character budgets and native tool rounds. The recent history limit also caps handovers at 64 messages. CLI harnesses manage their own ongoing context windows. No embedding service is required. Memory, task status, usage and messages are stored in plaintext in `ryn.db`. Provider definitions, project overrides and orchestration settings live in `workspace.json` in the ryn config folder.
- **Tool permissions** are available on each profile and the orchestrator. Explicit restrictions on the profile take precedence. Ryn checks permissions when dispatching tools. Project workers cannot use Ryn tools to control other chats. Delegation, follow-ups, file writes and memory saves ask by default. Deleting learned notes is disabled by default. Only use trusted projects, profiles, servers and endpoints. Permissions cover Ryn tools. External harnesses and programs have their own access to the computer.

### Check the built-in MCP bridge

Open **Settings → Agents → MCP servers** and select **Test bridge**. Ryn launches its own `ryn mcp` process, connects to a temporary private Unix socket and checks initialization, tool discovery and ping. The test uses a sample tool list. It makes no model requests, runs no external servers and does not check your CLI sign-in.

To try a real request, use **Home → Add project** to register a folder, then ask **Orchestrator** “List my Ryn projects and their default profiles.” With Claude Code or Codex, each managed turn starts a private bridge automatically. **Listening** means the socket is open. **Connected** means a client has initialized. **Idle** is normal between turns. The card keeps the last turn’s connection result until you quit. Ryn Native calls built-in tools directly.

**External servers** are optional for Ryn Native. Choose **Add server** to register a trusted stdio command. You can also add a server from **Generation and external tools** in a Ryn Native profile. Check its box to enable it for that profile. Servers run under your account and receive the current process environment. Keep credentials out of command arguments.

### Managed CLI chats

Select **Managed chat** under **Chat mode** in a Codex or Claude profile to use the composer when starting chats manually. Delegated work always uses managed mode. Codex uses `codex app-server --stdio`. Claude Code uses `claude --print` with bidirectional stream JSON. The adapters were checked with Codex CLI 0.179.0 and Claude Code 2.1.353. Custom CLI wrappers must support these protocols and flags. Ryn forwards supported approval requests and rejects unsupported requests. Non-interactive Claude Code skips its workspace trust dialog. Only delegate in trusted folders. Plain terminal sessions and arbitrary custom programs cannot be steered through the managed chat controls.

Authentication stays with the installed harness. Use credentials authorized for the selected mode. Check the [Codex app-server authentication guidance](https://developers.openai.com/codex/app-server) and [Claude Code credential and product terms](https://code.claude.com/docs/en/legal-and-compliance) before distributing or automating an integration. Ryn does not extract subscription tokens. Native profiles require a separately configured endpoint.

## Agent profiles

Open **Settings → Agents → Agent profiles → Add profile** or click **+** beside a project and choose **Add profile…** to create your first profile. Choose an agent and keep the suggested name or type your own. For Codex and Claude, leave the model blank to use the CLI default. Choose **Terminal** or **Managed chat** and an optional **Approval mode** for new chats, then click **Create profile**. Terminal chats start the CLI in that mode. Pressing **Enter** in the name field also saves the profile. Select **Make default** to change the launcher for future chats. The first profile is the default. The pencil opens editing and removal. Removing the default promotes the next profile.

- **Codex** and **Claude** support local chat history. Use **Default** for your CLI login. Open **CLI settings** to set a config folder for a separate account. This sets `CODEX_HOME` or `CLAUDE_CONFIG_DIR` for checks, sign-in and chats.
- Choose **Custom** under **CLI settings → Configuration** to change how Codex or Claude starts while keeping chat capture. For direct terminal chats, ryn adds `--no-daemon` to Codex and `--session-id <uuid>` to Claude.
- Choose **Custom** under **Agent** for another program or wrapper. ryn launches it in a project terminal with the arguments you specify. These sessions have no chat capture. An optional config folder sets `XDG_CONFIG_HOME`.

Right-click a project to start a chat with a specific profile, open a terminal in that folder or edit **Project defaults**. Choose the model and effort in a managed chat or use the CLI’s own controls in a terminal chat. Drag the main title bar to move the window. Dialogs open centered over a blurred background and have no drag handles.

Open **Instructions and permissions** to set the profile prompt, memory preference and tool permissions. Use **Back to profile** to return to the main form with your edits intact.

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

## Git worktrees and pull requests

A project that is the top folder of a Git repository gets a branch button beside its **+** on Home and in the sidebar. The button opens its Git page. So do **Worktrees and history** in the project's menu and **Ctrl + Shift + G**. The page has three tabs:

- **Worktrees** is a board with three columns: **In progress** for worktrees without a pull request, **In review** for those with an open one, and **Merged** for those whose pull request merged. Each card shows its branch, folder, latest commit, uncommitted changes, commits to push, chats, pull request and checks. Click a card to open its details beside the board, and click the board beside the cards to close them. The details show where the worktree stands, the next step with its button, then its chats, pull request and checks, commits and uncommitted files. The **⋯** menu opens the folder or a terminal and renames, moves or removes the worktree.
- **History** shows the newest 300 commits on every branch, remote branch and tag, with their graph. Each commit is drawn as its author's GitHub picture, or their initials when GitHub doesn't know them. Branch labels show their pull request number, and branches checked out in a worktree are shaded. Click a commit to see its message and each changed file with its lines. Click a file to show or hide them.
- **Pull requests** lists open pull requests, or merged and closed ones. **Merge** is beside an open one. Its **⋯** menu opens it on GitHub, shows its worktree or checks out its branch in a new one, and edits, drafts, closes or reopens it.

Each feature follows the same steps:

1. **New worktree** asks for a branch name and what to start from, by default the main branch on `origin`. Click **Start from** and type to find a branch. ryn fetches from `origin` first and makes the branch without an upstream. It can open a terminal or start a chat in the new folder.
2. Chats and terminals in a worktree run in its folder. In the sidebar they're listed under the worktree, inside its project. A worktree chat uses its project's defaults, instructions, allowed profiles and memory. Worktrees made outside ryn are listed too.
3. **Create pull request** pushes the branch to `origin` and opens the pull request. **Push** sends later commits, and **Merge** uses a merge method the repository allows.
4. Once the pull request has merged, **Clean up** removes the worktree's folder and local branch and archives its chats. ryn keeps the worktree while it has uncommitted changes, new files or commits that aren't in the pull request. **Remove worktree** removes an unmerged worktree and keeps its branch.

A worktree's **⋯** menu and its pull request's **⋯** menu also manage them:

- **Rename branch** renames the local branch. If the branch is on GitHub, ryn renames it there too, and its pull requests follow the new name.
- **Move folder** moves the worktree with `git worktree move`, and its saved chats with it. Their agents start a new session in the new folder and keep the conversation. Close the worktree's terminals first.
- **Edit** changes a pull request's title, description and base branch, and asks the people you name to review it. **Ready for review** and **Convert to draft** switch its draft state, and **Close** closes it without merging. **Reopen** opens a closed pull request again.

The sidebar lists a worktree under its project once it has a chat or a terminal. The Git page shows all of them.

New worktrees go in `~/.local/share/ryn/worktrees/<project>/<branch>`. Set **Worktree folder** in **Settings › Projects** to keep a project's worktrees elsewhere, such as beside it. Set **For all projects** to move the folder that holds every project's worktrees. The page refreshes every minute while it's open.

Pull requests use the [GitHub CLI](https://cli.github.com) and your `gh auth login`. ryn never stores a GitHub token. Authors' pictures come from `avatars.githubusercontent.com`. ryn matches a commit to its author through the GitHub CLI or a GitHub no-reply address, and keeps each picture for a week in `~/.cache/ryn/avatars`. Without `gh`, or for a remote that isn't on GitHub, the Worktrees and History tabs still work.

## Shortcuts

| Shortcut             | Action                         |
| -------------------- | ------------------------------ |
| Ctrl + ,             | Open or close Settings         |
| Ctrl + Shift + H     | Home                           |
| Ctrl + Shift + Y     | Archive                        |
| Ctrl + Shift + O     | Add project                    |
| Ctrl + Shift + N     | Choose a terminal or profile   |
| Ctrl + Shift + T     | Open terminal                  |
| Ctrl + Shift + G     | Git page of the current project |
| Ctrl + Shift + W     | Archive chat or close terminal |
| Ctrl + Shift + C / V | Copy or paste in the terminal  |

## Archive

Saved conversations stay under their project when you quit and reopen Ryn. After a restart the sidebar shows the session name or the first message of each saved chat. Select a managed chat to continue it. Closing a terminal leaves its captured conversation under the project. Select it to read the transcript and choose **Resume** to start the CLI again.

Right-click a chat in the sidebar and choose **Rename**. Enter a session name and select **Save**. Closing with unsaved changes lets you keep editing or discard them. The name stays with the saved conversation when you switch profiles, restart Ryn or restore it from Archive. For a plain terminal, the name lasts until the session ends.

To move a conversation to **Archive**, right-click it and choose **Archive**, then confirm **Archive chat**. You can also use **Ctrl + Shift + W** in a managed chat. Open **Archive** above Settings or press **Ctrl + Shift + Y** to search by title, project or profile. Select a row to read the messages.

Earlier versions did not record which chats you archived. On upgrade, existing saved chats appear under their projects.

- **Restore** reopens a managed chat under its project with its saved conversation, model and effort. For Codex and Claude terminals, Ryn uses the original CLI session ID and profile. The project must be registered and the original session must still be available to the CLI. You can read the archived messages even if the original files are gone.
- **Delete permanently** removes the chat, its messages, summaries and usage records from Ryn after confirmation. It leaves project files, separately saved memories and provider history intact.
- Empty chats, unsent drafts, shell output and custom programs have no archived conversation. In a supported terminal, **Messages saved locally** means Ryn has captured messages. The orchestrator keeps its own conversation.

ryn keeps a local SQLite database at `$XDG_DATA_HOME/ryn/ryn.db` (normally `~/.local/share/ryn/ryn.db`). Each chat has a project path, profile, provider session ID, timestamps and ordered user and assistant text. The file is created with owner-only permissions (0600). **Messages are stored in plaintext**, including any secrets you paste into a prompt or receive in a reply. Removing a project from Home keeps its history.

### Database explorer

Open **Settings → Database** to browse the local `ryn.db` file in read-only mode. Choose `chats` or `messages`, search across the table, and use **Previous** and **Next** to move through 25 rows at a time. **Schema** shows the selected table’s SQLite definition. Refresh to see new records.

Double-click a row or select **Inspect row** to read and copy full field values. The table displays local dates and the inspector shows raw timestamps. On a chat, **View messages** filters the messages table by that chat’s ID. Clear the search to see all messages again.

### How capture works

ryn reads structured messages from the initial Codex or Claude session launched by ryn, including custom configurations. It skips shell sessions, terminal scrollback, tool records, attachments and agent memory. It captures new messages in restored conversations under the same local ID. It does not import unrelated sessions or follow switches to other sessions inside a CLI. Open a new chat for each conversation you want to save.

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

Run `cargo test --locked -- --ignored` from a graphical desktop to exercise four concurrent interactive terminals and a native delegation with approval, streaming and a model switch. The test uses temporary directories and a local HTTP fixture. It requires no accounts.

## Reusing transitions

The shared motion settings scale the `QUICK` (100 ms), `NORMAL` (180 ms) and `LONG` (260 ms) durations. Use `transitions::stack` for crossfades, `enter` for content changes, `busy` for pending work and `animate` for custom frame callbacks. Use `transitions::slide` to wrap a sidebar and toggle it with `set_reveal_child`. For an overlay, keep a `transitions::Fade` alongside its widget and call `show(true)` or `show(false)`. The second argument to `Fade::new` sets the upward travel in pixels for a centered widget. Pass zero for a plain fade. Both effects respect GTK’s animation preference.

`modal::Modal` provides the blurred backdrop, disables the workspace and restores keyboard focus on close. It captures the background when opened and refreshes it on resize. The terminal continues to run behind the snapshot. `modal::attach_dialog` places dialogs above the workspace and blurs the content beneath them, including any open editors. `connect_dismiss` distinguishes a backdrop click from a drag using GTK’s drag threshold.
