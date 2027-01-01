# Contributing to Overseer

Thanks for helping. Bug reports, ideas, docs fixes and code are all welcome.

## Before you start

- **Bugs**: open an issue with your OS, Overseer version (`Overseer --version`), Claude Code version (`claude --version`) and what you expected. If it's about reading sessions, a few redacted transcript lines help a lot.
- **Bigger changes**: open an issue first so we can agree on the approach. Check the [roadmap](ROADMAP.md) for what's planned.
- **Security issues**: please don't open a public issue. See [SECURITY.md](SECURITY.md).

## Setup

1. Install [Rust](https://rustup.rs), and on Linux the libraries listed in the [README](README.md#build-from-source).
2. `cargo test --workspace` runs the tests. `cargo clippy --workspace --all-targets` and `cargo fmt --all` keep CI happy.
3. `cargo run --profile quick -p overseer-app -- --demo` runs the app on made-up data, so you don't need Claude Code installed and your own sessions stay private.

Any editor with rust-analyzer works. The pages in `crates/app/ui` are built into the program, so run it again after changing one. Script errors end up in `~/.overseer/errors.log`.

## Where things live

- `crates/core`: all logic, no UI. **Put new behaviour here and test it.** Its tests are in `crates/core/tests/core`.
- `crates/app/src/views.rs`: what each page shows, as ready-made text and numbers.
- `crates/app/src/commands.rs`: everything a page can ask for. Check what comes in here: a page is not trusted.
- `crates/app/src/state.rs`, `desktop.rs`, `updater.rs`: background work, windows, tray, notifications, updates.
- `crates/app/ui`: one JavaScript file per page, with helpers in `lib.js`. Colours (dark and light) are in `colors.css`.

[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains the data sources and how they fit together.

## Ground rules

These keep Overseer trustworthy, so pull requests that break them won't be merged:

1. **Only documented settings.** Write to Claude Code's config only through keys documented at [code.claude.com/docs](https://code.claude.com/docs), and only through the `settings` module, which keeps other keys, backs up the file and refuses invalid JSON. Prefer the official `claude` CLI where one exists.
2. **No network calls** from Overseer itself except the update check, and no telemetry.
3. **Never read credentials** (`.credentials.json`, keychains, tokens).
4. **Ask before anything destructive or outward-facing** (use `confirm` from `app.js`), and prefer reversible actions such as moving to trash.
5. **Pass arguments as lists** (`std::process::Command`), never by building shell strings from user data.
6. **Accessible controls.** Use real buttons, checkboxes and dialogs, and give icon-only controls an `aria-label`.
7. **Plain language** in the UI: say what happens, not how it's implemented.

## Pull requests

- One topic per pull request, with a short description of what changed and why.
- Add or update tests for anything in `crates/core`.
- Include a screenshot for visible UI changes (use `--demo` so no personal data shows).
- CI builds and tests on Windows, macOS and Linux; please make sure it's green.

## Releasing (maintainers)

1. Update `version` in `Cargo.toml` (then run `cargo check` so `Cargo.lock` follows) and `CHANGELOG.md`.
2. Tag `vX.Y.Z` and push the tag. The release workflow builds every platform plus the Windows installer (tested by a silent install and uninstall) and creates a **draft** GitHub release with checksums.
   To build the installer locally: `pwsh installer/build-installer.ps1 -SkipTest` (needs Inno Setup 6; without `-SkipTest` it also installs and removes Overseer on your PC).
3. Check the draft, then publish it.

By contributing you agree that your contributions are licensed under the [MIT License](LICENSE), and to follow the [Code of Conduct](CODE_OF_CONDUCT.md).
