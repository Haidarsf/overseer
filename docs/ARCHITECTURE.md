# Architecture

## Data sources

Overseer combines four sources, from least to most precise. Each feature uses the best one available and says which one it used.

| Source | Where | Gives | Notes |
| --- | --- | --- | --- |
| Transcripts | `~/.claude/projects/<project>/<session>.jsonl`, plus `<session>/subagents/*.jsonl` | Model, token usage per call, tool calls, prompts, replies, errors, skills offered | Internal format; parsed defensively by `transcript` |
| Live session files | `~/.claude/sessions/<pid>.json` | Which sessions are open, busy or idle, their names | Checked against running processes |
| Hooks (optional) | `~/.overseer/events/<session>.jsonl`, written by `Overseer hook` | The exact tool running, permission prompts, stops, session start and end | [Documented feature](https://code.claude.com/docs/en/hooks); registered async so it can't slow Claude down |
| Status line (optional) | `~/.overseer/statusline/<session>.json`, written by `Overseer statusline` | Exact context use and window size, cost, **plan limits** (5-hour and 7-day percentages and reset times) | [Documented feature](https://code.claude.com/docs/en/statusline); plan limits appear for Pro and Max plans after the first reply |
| Permission hook (optional) | `~/.overseer/pending/<id>.json` and `answers/<id>.json`, exchanged with `Overseer permission` | Permission prompts you answer in the app | Synchronous [PermissionRequest hook](https://code.claude.com/docs/en/hooks). It only waits while the app is running (heartbeat file `~/.overseer/app.alive`) and gives up after the configured time, so Claude Code then asks in the terminal |

## Flow

```
Claude Code ──writes──▶ transcripts, live session files
     │
     ├─ hook ──────────▶ Overseer hook ───────▶ ~/.overseer/events
     ├─ status line ───▶ Overseer statusline ─▶ ~/.overseer/statusline
     └─ permission ────▶ Overseer permission ─▶ ~/.overseer/pending  ◀── answers ── app
                                     │
                 folder watcher + 15 s fallback scan
                                     ▼
                         store (crates/core, own thread)
          incremental reads · saved index · live state · alerts
                                     │  snapshot of all sessions
                                     ▼
             state ─▶ views (ready-made page data) ─▶ pages (crates/app/ui)
                                     │
                     notifications · tray icon · mini window
```

## crates/core

- **`store`** keeps one `Session` per transcript. It reads only the bytes appended since the last pass (complete lines only), several files at a time, saves an index to `~/.overseer/cache` so restarts don't re-read gigabytes, and watches the folders so updates arrive within about a second. A full pass every 15 seconds covers anything the watcher misses. It works on its own thread and hands out snapshots, so a big scan never holds up the window.
- **`history`** copies each transcript's usage records to `~/.overseer/usage-history.json` whenever the index is saved. While a transcript exists its entry is refreshed from it; once Claude Code deletes it (`cleanupPeriodDays`, 30 days by default), the last copy stays, so reports keep the full history. Keys are transcript paths, so nothing is counted twice.
- **`transcript`** turns one JSONL line into updates. Usage is counted once per message id for the whole file (streaming writes the same message several times, sometimes far apart) while keeping the final output count. Unknown or malformed lines are skipped.
- **`permissions`** is the `permission` entry point and the app side of it: pending requests, answers, the decision JSON Claude Code expects (allow, deny with a message, or allow with an `addRules` update saved to the place you pick) and removing a rule again.
- **`updates`** asks GitHub for the latest published release, compares versions, picks the Windows installer for this machine (only from this repository's release downloads), checks it against GitHub's SHA-256 digest or the `.sha256` file next to it, and runs it with `/SILENT /RELAUNCH`. It only installs itself when `unins000.exe` sits next to the app, i.e. the copy came from the installer.
- **`integration`** contains the `hook` and `statusline` entry points (which must never fail, block or print anything that changes Claude's behaviour) and installs and uninstalls them in `settings.json`.
- **`settings`** is the only code that edits `settings.json`. It re-reads before each change, keeps every other key and their order, makes a one-time backup, writes atomically, and refuses invalid JSON.
- **`claude_cli`, `system`** handle the operating-system work. Every process gets its arguments as a list.
- **`reports`, `alerts`, `conversation`, `redact`, `claude_files`** are what their names say. **`demo`** writes a made-up Claude folder for `--demo`.

## crates/app

- The same executable is the app and the hook, status-line and permission commands. `main.rs` decides which before anything of the window is loaded: hooks run for every tool call, so they have to start quickly.
- `state.rs` owns the store, notices finished turns and alerts, and tells open windows that something changed. A hidden window gets nothing, and its web view is closed after five minutes in the tray to give back its memory.
- `views.rs` turns a snapshot into JSON with the final texts for one page. Pages ask for their own data, so nothing is worked out for a page you aren't looking at.
- `ui/` is plain HTML, CSS and JavaScript modules, without a framework or a build step. `lib.js` updates only the parts of the page that changed, so focus, scrolling and half-typed text survive a refresh. Text is always set as text, never as HTML.
- The pages can't reach the network (content security policy) or the file system. They can only call the commands in `commands.rs`, which check files and folders against what Overseer itself lists.
- Extensions are pages in sandboxed frames with a policy of their own; see [EXTENSIONS.md](EXTENSIONS.md).

## Known limits

- The transcript format is internal to Claude Code and may change. Tests in `crates/core/tests` pin the parts Overseer relies on.
- Without the status line, the context window size is inferred (200k, or 1M once usage passes 200k), and plan limits aren't available.
- The docs don't say whether hooks and the status line run in the Claude desktop app's Code tab; the transcripts and live session files work everywhere.
- Overseer can't type into a running terminal, so replies to Claude still happen there.
- A running session's model can't be changed from outside. Overseer changes defaults, starts new sessions, or continues a conversation as a copy (`--fork-session`) on another model.
