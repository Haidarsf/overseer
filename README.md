<p align="center">
  <img src="assets/icon.png" width="96" alt="Overseer icon">
</p>

<h1 align="center">Overseer</h1>

<p align="center">
  <b>See and steer your Claude Code sessions.</b><br>
  A desktop companion for Windows, macOS and Linux that shows what every Claude Code session is doing
  and lets you change models, skills, plugins, permissions and more without editing config files by hand.
</p>

<p align="center">
  <a href="https://github.com/Haidarsf/overseer/actions/workflows/ci.yml"><img src="https://github.com/Haidarsf/overseer/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT license"></a>
</p>

> Overseer is an independent, community project. It is not made, endorsed or supported by Anthropic.
> "Claude" and "Claude Code" are trademarks of Anthropic.

![Overview: every session, with a permission request answered inline](docs/screenshots/overview.png)

## Why

When you run several Claude Code sessions, it's hard to tell which one is working, which one is waiting for your permission, how full each context window is, and how close you are to your plan limits. Changing settings means editing `settings.json` by hand. Overseer puts all of that in one window.

## Features

**See**
- **Every session at a glance**: needs you, working, your turn or done, and what each one is doing right now
- **Context window gauge**: exact from Claude Code's status line, or estimated from the transcript
- **Plan usage**: your real 5-hour and weekly usage with reset times (from the status line), and which sessions used it
- **Session log**, tools and MCP servers used, skills invoked, subagents, files changed, and the full conversation
- **Activity**: new tokens per hour over the last day, plus the models, tools and skills of the last 7 days
- **Reports** by day, project, model or session, with an API-equivalent cost estimate and CSV export. Overseer keeps its own usage history, so reports still count conversations after Claude Code deletes them (after 30 days by default)
- **Search** across every conversation on your machine

**Steer**
- **Answer permission prompts from Overseer**: allow once, always allow (in this project or all projects) or deny with a note telling Claude what to do instead, from the overview, the bell, the mini window or the keyboard (A / D)
- Default **model**, **effort** per model, **permission mode** and output style for new sessions
- **Presets** such as "Quick & cheap" or "Deep work", applied as defaults or used to start a session
- **Skills**: on, name only, only via /command, or off (Claude Code's `skillOverrides`); create or install skills
- **Plugins**: enable, disable, uninstall, and install from the marketplace
- **MCP servers**: check status, add and remove
- **Permission rules**, **hooks**, **CLAUDE.md** instructions, **agents** and **slash commands**
- **Sessions**: start one in any folder with any model, resume one, open it in the Claude desktop app, continue it as a copy on another model, or stop it (gracefully first)

**Stay informed**
- **Tray icon** that changes colour: idle, working, or needs you
- **Desktop notifications** when Claude finishes, needs permission, keeps hitting errors, nears a context or plan limit
- **Mini window**: small and always on top, with plan usage and Allow / Deny buttons
- **Hide private info** blurs session titles, prompts, commands, paths and project names for screenshots and screen sharing
- A native-feeling window: menu bar, command palette (Ctrl+K), keyboard shortcuts, light and dark themes in Claude's colours, screen-reader friendly controls

| Session | Settings |
| --- | --- |
| ![Session with a permission request](docs/screenshots/session.png) | ![Settings](docs/screenshots/settings.png) |
| **Dark theme and command palette** | **Reports** |
| ![Dark theme](docs/screenshots/dark.png) | ![Reports](docs/screenshots/reports.png) |

<p align="center"><img src="docs/screenshots/mini.png" alt="Mini window" width="320"></p>

## Install

Download the latest release from [Releases](https://github.com/Haidarsf/overseer/releases):

- **Windows 10 and 11**: `Overseer-Setup-<version>-x64.exe` installs Overseer for your user account (no administrator rights needed), adds it to the Start menu, and can start it when you sign in. Uninstalling removes the hooks and status line Overseer added to Claude Code and asks whether to delete its own data. A portable `.zip` is also available.
- **macOS and Linux**: unpack the `.tar.gz` and run `Overseer`.

Overseer is a single file. It draws its window with the web view your system already has: WebView2 on Windows (part of Windows 11 and up-to-date Windows 10), WebKit on macOS, and WebKitGTK on Linux.

**Updating:** Settings → Updates → **Check for updates** (also in the Help menu). If you installed with the Windows installer, **Download and install** fetches the new installer, verifies its SHA-256 checksum, installs it quietly and restarts Overseer. On macOS, Linux and the portable `.zip`, it opens the download page.

- **Windows**: builds aren't code-signed yet, so SmartScreen may warn you. Choose *More info → Run anyway*, or build from source.
- **macOS**: the app isn't notarized yet. After unpacking, run `xattr -dr com.apple.quarantine overseer-osx-*` or right-click → Open.
- **Linux**: needs WebKitGTK 4.1 (`libwebkit2gtk-4.1-0`) and `libayatana-appindicator3-1`, a desktop with a system tray for the tray icon; `notify-send` for notifications.

Package-manager manifests for winget, Scoop and Homebrew are in [`packaging/`](packaging), ready to submit once there's a signed release.

## Try it without Claude Code

```sh
Overseer --demo
```

Demo mode makes up a handful of sessions in a temporary folder and points Overseer at it. Your real `~/.claude` is not read or changed. Plugin and MCP actions still run the real `claude` command, so don't click them in demo mode unless you mean it.

## Live data (optional, recommended)

Out of the box Overseer reads Claude Code's session logs. Optional switches in **Settings → Live data** make it exact, instant and interactive. All are standard Claude Code features written to your `settings.json`:

| Switch | What it adds | How |
| --- | --- | --- |
| **Live events** | The exact tool being run, permission prompts the moment they appear, finish notifications | Registers `Overseer hook` as an async [hook](https://code.claude.com/docs/en/hooks) for session, prompt, tool, permission, notification and stop events. It appends the event to `~/.overseer/events/`, prints nothing and always exits 0, so it never changes what Claude does. |
| **Status line** | Exact context use and your real 5-hour and weekly plan limits | Sets Overseer as your [status line](https://code.claude.com/docs/en/statusline). It saves the JSON Claude Code sends and prints a one-line summary. Overseer won't replace an existing status line without asking. |
| **Answer permission prompts here** | Allow, always allow or deny (with a note) from Overseer | Registers `Overseer permission` as a [PermissionRequest hook](https://code.claude.com/docs/en/hooks). While the Overseer window is running, the hook hands the request to the app (via `~/.overseer/pending`) and waits for your answer, up to a time you choose (1 minute by default). If you don't answer, or Overseer isn't running, it prints nothing and Claude Code asks in the terminal as usual. "Always allow" uses Claude Code's own suggested rule and saves it where you pick; the toast lets you remove it again. |

Turning a switch off removes exactly what Overseer added and nothing else. Claude Code's docs don't say whether hooks and the status line run in the Claude desktop app's Code tab, so Overseer always falls back to the logs. Overseer can't type into a running terminal, so replies to Claude still go in the terminal; use **Resume** or **Open in Claude desktop app** to jump there.

## Privacy and safety

- **Local only.** Overseer has no telemetry. Its only network request of its own is the update check, which runs when you click it (or daily, if you turn that on). Other network activity comes from `claude plugin` and `claude mcp` commands you trigger.
- **Never reads your credentials** (`~/.claude/.credentials.json`).
- **Careful edits.** Every change goes through Claude Code's documented `settings.json` keys or the official `claude` CLI. The file is re-read before each change, other keys are kept, a backup (`settings.json.overseer-backup`) is written before the first change, and an invalid file is never overwritten.
- **Confirmations** before stopping a session, installing or uninstalling plugins, adding or removing MCP servers, and removing rules or hooks. Deleted agents and commands go to `~/.overseer/trash`.
- **No "bypass permissions" switch.** Overseer deliberately doesn't offer it.

More detail in [docs/PRIVACY.md](docs/PRIVACY.md).

## Build from source

You need [Rust](https://rustup.rs) 1.85 or newer. On Windows that includes the Visual Studio C++ build tools; on Linux also install `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev` and `libxdo-dev` (or your distribution's equivalents).

```sh
git clone https://github.com/Haidarsf/overseer.git
cd overseer
cargo test --workspace                        # run the tests
cargo run --profile quick -p overseer-app     # run the app
cargo run --profile quick -p overseer-app -- --demo
cargo build --release -p overseer-app         # the finished program, in target/release
```

There is no JavaScript build step and no Node.js: the window's pages are plain files in `crates/app/ui`.

## How it works

| Piece | What it does |
| --- | --- |
| `crates/core` | Everything that isn't UI: reads transcripts incrementally with a saved index, watches folders for changes, merges hook and status-line data, edits settings safely, runs the `claude` CLI, alerts, reports, search, redaction. No UI dependencies; covered by tests. |
| `crates/app` | The [Tauri](https://tauri.app) app: windows, tray icon, notifications, updater, and the `hook`, `statusline` and `permission` commands. |
| `crates/app/ui` | The window's pages: plain HTML, CSS and JavaScript. They only draw what `crates/app` sends them. |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the data sources and design, and [docs/EXTENSIONS.md](docs/EXTENSIONS.md) for the experimental extension API.

Overseer reads Claude Code's local files, some of which (session transcripts) are an internal format that can change between releases. Parsing is defensive and covered by tests; if something looks wrong after a Claude Code update, please [open an issue](https://github.com/Haidarsf/overseer/issues).

## Contributing

Contributions are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md) and the [roadmap](ROADMAP.md).

## License

[MIT](LICENSE) © 2026 Haidar Saifaldeen
