# AGENTS.md

Instructions for AI coding agents (Claude Code, Codex, Cursor, Copilot and others) working in this repository. Humans should read `CONTRIBUTING.md`; this file summarises it and adds what an agent needs to know. If the two disagree, `CONTRIBUTING.md` wins and this file should be fixed.

Everything an agent needs is in this file and the documents it links. Do not rely on local, uncommitted tool folders (such as `.claude/`) for project rules.

## The project

Connected Care Wi-Fi 7 is a UCL COMP0016 team project with Intel. It is a Rust application that runs entirely on a local machine and turns Wi-Fi 7 Channel State Information (CSI) into occupancy tracking, zone triggers and fall alerts. The user interface is a native Bevy desktop app.

**Current workspace**

- `apps/viewer` (package `cc-viewer`): the Bevy app, split into plugins with a pipeline bridge fed by a fake source (see `docs/VIEWER.md`).
- `crates/cc-core`: the shared data contracts, plug-in traits and plug-in config loader.
- `crates/cc-mapping`: the room configuration and voxel grid.
- `crates/cc-pipeline`: the headless stage wiring, latency metrics and runner, with fake stages for now (see `docs/PIPELINE.md`).
- `crates/cc-sim`: the scripted scene loader and synthetic CSI source (see `docs/SIMULATOR.md`).
- `crates/cc-fall`: the temporary stub threshold fall classifier, to be replaced by the external collaborator's model (see `docs/FALL_CLASSIFIER.md`).
- `crates/cc-prompt-log`: developer tooling, not part of the pipeline. Logs AI agent prompts to `ai-logs/` from the hook configs shared in the repository, checks the set-up (`setup`, `doctor`) and writes the PR prompt summary (see `docs/PROMPT_LOGGING.md`).

The target architecture includes two future crates (`cc-dsp` and `cc-alerts`). See `docs/ARCHITECTURE.md` for their planned responsibilities. The backlog lives in GitHub issues and the project board "Connected Care Wi-Fi 7".

## Read before changing anything

| Document | What it tells you |
| --- | --- |
| `SPECIFICATION.md` | Requirements (FR-01 to FR-14) and acceptance targets. When you cite a requirement, give its number and name, for example "FR-04 (spatial triggers)", so a renumbering cannot silently change its meaning |
| `CONTRIBUTING.md` | Workflow, Definition of Done, coding, zero-cloud and privacy rules |
| `docs/ARCHITECTURE.md` | Target crate layout, data flow, plug-in traits, dependency rule |
| `docs/ROLES.md` | Areas, area leads and how reviews are routed |
| `docs/adr/` | Accepted decisions. Do not contradict an accepted ADR |

## Commands

The Rust toolchain is pinned in `rust-toolchain.toml`; `rustup` installs it automatically on first use. Do not change the pinned version without an issue.

```sh
cargo run -p cc-viewer                                  # run the desktop app
cargo run -p cc-pipeline -- config/plugins.example.toml # run the headless pipeline with fakes
cargo fmt --all                                         # format
cargo fmt --all -- --check                              # CI format check
cargo clippy --workspace --all-targets -- -D warnings   # CI lint, warnings are errors
cargo test --workspace                                  # CI tests
git config core.hooksPath .githooks                     # enable commit and pre-push hooks, once per clone
.githooks/test-hooks                                    # test the hooks after changing them
```

On Linux, Bevy needs these system packages (the same list CI installs):

```sh
sudo apt-get install -y --no-install-recommends \
  pkg-config libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev
```

The `[profile.dev]` settings in the root `Cargo.toml` optimise dependencies in debug builds because Bevy is unusably slow without them. Keep them.

The first build compiles Bevy and takes several minutes. That is normal.

## Architecture rules

- Only `apps/viewer` may depend on Bevy. Every crate under `crates/` is headless and unit-testable.
- Crates communicate only through types and traits defined in `cc-core`. A crate must not depend on another stage crate (for example, `cc-mapping` never imports `cc-dsp`); `cc-pipeline` wires them together.
- **`cc-core` contracts are sensitive.** Changing its data types or traits needs an ADR and a review from the Platform & Integration lead. If your task needs such a change, stop and say so instead of making it silently.
- Hardware sits behind one of the four traits (`CsiSource`, `FallClassifier`, `AuxSensor`, `AlertSink`) and a cargo feature that is off by default. Implementations are chosen by a local config file. No dynamic library loading.
- The fall-detection model (FR-03, fall detection classifier) comes from an external collaborator. Only build the `FallClassifier` seam and the stub classifier; do not write ML training code or create model-training tasks.
- New crates go in `crates/`, are named `cc-<name>`, and take `version`, `edition`, `rust-version` and `publish` from the workspace (`version.workspace = true` and so on). Shared dependency versions go in `[workspace.dependencies]`.

## Rust rules

- Put `#![forbid(unsafe_code)]` in every crate except hardware driver crates. In a driver crate, keep `unsafe` blocks minimal and explain each one in a comment.
- Errors: `thiserror` in library crates, `anyhow` in applications.
- No `unwrap()` or `expect()` outside tests. Return errors instead.
- Document every public item with `///`.
- Add or update tests with every change. Tests must run without hardware or network.

## Zero-cloud and privacy rules

These are hard requirements (FR-05 local edge processing, FR-06 privacy-first testing), not preferences.

- No outbound network code: no HTTP clients, telemetry, crash reporting or update checks.
- Any listener binds to `127.0.0.1` only, never `0.0.0.0`.
- Before adding a dependency, check that it does not pull in network clients. Mention every new dependency in the PR description.
- Never commit real CSI captures (`*.pcap`, `*.pcapng`, anything under `/data/`), recordings of real people, names, room numbers or anything else that could identify a person.
- Never commit large data files, `.env` files, secrets, or local tool folders such as `.claude/`, except the shared hook configs `.claude/settings.json`, `.codex/hooks.json`, `.cursor/hooks.json`, `.gemini/settings.json` and `.github/hooks/prompt-log.json`. Change those only for prompt logging, or, in `.gemini/settings.json`, for the `context.fileName` setting that makes Gemini CLI read this file.
- Use simulated data by default. A public dataset may only be used after it has an entry in `docs/DATA_PROVENANCE.md`.
- Results measured on the simulator must be described as "simulator-verified", never as "hardware-verified".

## Git and pull request workflow

- **Issue first.** Every change has a GitHub issue. If there is none, ask the user before creating one.
- **Never commit or push to `main`.** Work on a branch named `type/short-name` (types: `feat`, `fix`, `docs`, `chore`, `refactor`, `test`, `ci`), created from an up-to-date `main`.
- **Commits** follow "Commits" in `CONTRIBUTING.md` (Conventional Commits 1.0.0, scope required, issue number required): `type(scope): description (#<issue>)`, for example `feat(cc-dsp): add Hampel outlier filter (#12)`. Types: `feat`, `fix`, `perf`, `docs`, `chore`, `refactor`, `test`, `ci`. One scope per commit; work in two areas is two commits.
- **Commit size:** under 200 changed lines, not counting `Cargo.lock` or binary files. Add a `Large-Commit: <reason>` trailer only for scaffolding or generated files, never to get around splitting real work.
- **Hooks:** make sure `git config core.hooksPath` is `.githooks` before committing. Never use `--no-verify` to get past a failing hook; fix the problem instead.
- **Pull requests** target `main` and use `.github/pull_request_template.md`. The title is `type(scope): description` with no number. One PR covers one parent issue plus any of its sub-issues, with one `Closes #<issue>` line per issue. The link is required: it is how the area lead gets requested as reviewer. Unrelated changes go in separate PRs. There is no line limit on a PR.
- **Changelog:** `CHANGELOG.md` is generated by git-cliff from `cliff.toml` at release time. Do not edit it by hand.
- CI (`.github/workflows/ci.yml`) must be green. PRs are merged with a merge commit, not squashed; fold `fixup!` commits in with `git rebase -i --autosquash main` before merging.
- Do not commit, push, open PRs, create issues or edit the project board unless the user asked you to. One exception: at the end of a session you may commit the member's own `ai-logs/<member>.jsonl` in its own `chore(ai-logs)` commit without asking (see "AI-assisted work"). Never push it unless asked.

## AI-assisted work

The full rule is in "AI-assisted work" in `CONTRIBUTING.md`. In short: the human who submits the work is its author. Never act under an AI tool's own GitHub account, do not add `Co-Authored-By` trailers for AI tools to commits, do not add "Generated with ..." footers to pull requests, and never add links to AI tool sessions or chat threads, or hidden attribution comments. Every issue and pull request you draft must end with a short, plain one-line disclosure, for example "This was drafted by Claude and reviewed by me before being submitted."

Prompts are logged to `ai-logs/<member>.jsonl` by the `cc-prompt-log` hook (see `docs/PROMPT_LOGGING.md`). Do not edit or delete other members' log files. Before you end a session that changed `ai-logs/<member>.jsonl`, check it for personal data and commit it in its own `chore(ai-logs): update prompt log (#<issue>)` commit, never mixed with other work. Never edit anything between the `<!-- ai-prompts:start -->` and `<!-- ai-prompts:end -->` markers in a PR body: CI writes it.

## Reviews

Each issue's area lead is its default reviewer. Labels, the project board's "Lead reviewer" field and PR review requests are set automatically from the `area:` label; see "How review routing works" in `docs/ROLES.md`. The mapping lives in `.github/area-leads.json`. Do not edit that file or `.github/CODEOWNERS` unless the task is about changing leads.

## Before you say a task is done

1. Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`, and report what they actually printed. Do not claim they pass without running them.
2. Check every acceptance criterion in the issue and say which ones are met.
3. If something could only be checked on hardware, say it was not verified.
