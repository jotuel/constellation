# AGENTS.md

Guidance for AI coding agents working in this repository. Read this before editing.

## What this is

`constellation` ("Constellation") — a Matrix client for the COSMIC desktop, built with [libcosmic](https://github.com/pop-os/libcosmic) (over iced) and [matrix-rust-sdk](https://github.com/matrix-org/matrix-rust-sdk). **Alpha quality**; expect breaking changes. Targets stable 1.0 alongside matrix-rust-sdk / iced stable releases.

Rust edition 2024.

## Commands

```sh
cargo run --release                # run the app (also: cargo run)
cargo build --release              # build only
cargo test                         # run unit tests (inline #[cfg(test)] mod tests + tests.rs files)
cargo test --features wgpu         # run tests with the optional wgpu feature
cargo clippy --all-targets         # lint
cargo fmt -- --check               # formatting check (no committed rustfmt.toml; use defaults)
```

Build features:
- `default = ["video-player"]`
- `wgpu` — enables `libcosmic/wgpu` (explicit GPU backend; libcosmic also pulls `wgpu` unconditionally today).
- `video-player` — in-app video playback of received videos via [`iced_video_player`](https://github.com/wash2/iced_video_player) (GStreamer). Needs GStreamer dev libraries to build (`libgstreamer1.0-dev`, `libgstreamer-plugins-base1.0-dev`) and GStreamer plugins at runtime. Build without it: `cargo build --no-default-features`.

Linker: `.cargo/config.toml` passes `-Wl,--no-keep-memory` to the linker and sets `[profile.dev.package."*"] debug = 0` — relieving virtual memory pressure on low-RAM machines during LTO and dev/test linking. Keep them unless you have a reason to drop them.

Lint policy: `[lints.rust] unused_imports = "warn"` in `Cargo.toml`. Do not leave unused imports.

## Architecture — Model-View-Update (Elm)

libcosmic/iced is the Elm architecture: **State** (`&mut self`), **Message** (enum), **update** (pure transition), **view** (pure render). Keep update/view pure. For the full pattern, widget styling, UI automation, and profiling guidance, load the `cosmic` skill — do not reinvent its guidance here.

Entry point: `src/main.rs` installs the `rustls` ring provider, force-loads i18n, sets up `tracing`, then calls `cosmic::app::run::<Constellation>(...)`. Global allocator is `mimalloc` (`#[global_allocator]`).

Module map:

| Module | Responsibility |
|---|---|
| `constellation/` | App core: `app.rs` (update/view wiring), `mod.rs` (state & sub-states `LoginState`, `ComposerState`, `SidePanelsState`, messages), `state.rs`, `scroll.rs` (`TimelineScrollState`, `ScrollTracker`), `session_state.rs`, `keybind.rs`, `subscriptions.rs`, `handlers/` (`composer`, `media`, `permalinks`, `rooms`, `search`, `session`, `shortcuts`, `timeline/{mod,media_fetch,scroll,panels}`, `update`, `tests`) |
| `view/` | Pure view functions: `app`, `about`, `chat/` (`mod`, `timeline`, `items`, `emoji_picker`, `header`, `composer`, `search`, `panels`), `login`, `switcher`, `verification`, `error`, `tests` |
| `matrix/` | matrix-rust-sdk integration: `mod.rs`, `auth.rs`, `calls.rs`, `image_pack.rs`, `messaging.rs`, `search.rs`, `spaces.rs`, `sync_room_data.rs`, `timeline_state.rs`, `tests.rs` |
| `settings/` | Config UI: `user`, `space`, `room`, `shortcuts`, `config`, `app`, `widgets` — each with its own MVU cycle |
| `utils/` | `cache` (`BoundedCache`), `i18n`, `ipc`, `item`, `og`, `permalink`, `preview`, `rich_text`, `search_query`, `unified_push`, `widget` |

Runtime: single Tokio runtime; E2E encryption, SSO login, and SQLite store via matrix-rust-sdk features.

## Conventions

**i18n — Fluent, mandatory for user-facing strings.**
- Strings live in `res/i18n/<lang>/constellation.ftl` (fallback language `en`, domain `constellation`).
- Use the exported `fl!` macro: `fl!("message_id")` or `fl!("message_id", args...)`. Never hardcode English in the UI.
- Config in `i18n.toml`; loader is `LazyLock`-initialized in `src/utils/i18n.rs`.

**Theming — never hardcode colors.** Use semantic theme colors (`theme.palette.*`) so Light/Dark modes both render. Use `self.core.system_theme()` for theme props in view helpers. Prefer libcosmic widgets over raw iced.

**Performance — avoid avoidable allocations in render/subscription paths.** Use bounded caches (`BoundedCache`) for long-lived UI caches, avoid blocking I/O on the UI thread, and use the `profiling` Cargo profile for profiling builds: `cargo run --profile profiling` (inherits release, thin LTO, `debug = 1`, no strip).

**Testing**
Property-based testing using the `hegel` skill. Run tests with `CONSTELLATION_IN_MEMORY_KEYRING=1 cargo test` (or `-j 1 --lib` on low-RAM machines).

## Gotchas

- **Single-instance lock:** the `single-instance` libcosmic feature is active. If the app is already running, `main.rs` short-circuits (notifies the existing instance). Kill stray processes before debugging if a new run won't start.
- **Custom URI scheme:** `fi.joonastuomi.constellation` is handled as `argv[1]` in `main.rs`. OIDC callbacks use the single-slash form `fi.joonastuomi.constellation:/callback` (required by MAS); the internal permalink wrapper uses `fi.joonastuomi.constellation://open?url=…`. `--notify` is a special argv flag for notification relaunch.
- **Lazy store decryption:** if the matrix SQLite store is recreated/cleared (e.g. keyring reset), clear associated lazy cache/search directories too, or you get `invalid MAC of the store key` later.
- **`edition = "2024"`** — use 2024-era Rust idioms; keep the toolchain current via `rustup`.

## Delegation

Some tasks produce or require visual artifacts the orchestrator may not be able to inspect directly — app screenshots, profiling flame graphs, UI layout captures. When a task needs **image/vision analysis** (reviewing a screenshot, inspecting a heap/CPU capture, or reading any rendered image output), delegate the analysis to a subagent capable of image understanding instead of guessing from filenames or metadata. Route the work to a subagent, have it describe and verify what it sees, and act on its report.

## Skills

Project-specific skills live in `.agents/skills/`. Load the relevant one before working in its domain rather than improvising:

`cosmic` (libcosmic MVU, UI automation, and profiling), `hegel` (property-based testing), `changelog` (CHANGELOG generation), `gitbutler` (version control via `but` instead of `git`), `humanizer` (natural copy editing).

<!-- gitbutler-agent-setup:start -->
## Version control

- Use GitButler (`but`) for version-control inspection and write operations, including status, diffs, branching, committing, pushing, and history edits.
- Assume multiple agents may be working in this repository. Do not move, amend, squash, discard, commit, push, or otherwise modify another agent's work unless the user asks.
- For commit just/only/specific changes on a new branch (selected-change requests), use the two-command fast path from the GitButler skill: `but diff`, then `but commit -b <branch> -m "message" <id> <id>`.
- For that fast path, after the commit succeeds, stop and summarize; do not run separate branch, staging, status, or diff commands unless the commit output is missing information you need.
- Use the installed GitButler skill for command recipes and syntax before guessing flags, using `--help`, or translating Git habits directly.
- Mutation commands report their result without appending workspace status. Add `--status-after` only when the next step needs resulting workspace IDs or details; otherwise do not rerun status or diff to verify success.
- Use a dedicated GitButler branch for each agent session, unless the user asks for a different branch structure. Commit only changes that belong to that session.
- Do not push or open pull requests unless the user asks.
- Keep commit messages and pull request descriptions succinct: explain what changed, why it changed, and any important decision.

### Amend local fixes into the right commits

- For small cleanup or follow-up fixes, amend an unpublished local commit when the change clearly belongs with that commit's intent.
- Do not create tiny fixup commits unless the user asks.
- Use GitButler to move the relevant changes into the commit where they belong.
- Ask before rewriting pushed, reviewed, shared, or ambiguous history.

### Split unrelated changes into separate commits

- If one file contains unrelated changes, split them by hunk instead of committing the whole file.
- Keep tests with the behavior they verify.
- Split generated output, docs-only edits, or mechanical cleanup into separate commits when each commit remains coherent on its own.
- If the split is ambiguous, summarize the options before committing.
<!-- gitbutler-agent-setup:end -->
