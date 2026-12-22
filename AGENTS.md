# Repository Guidelines

## Project Overview

`gitcheck` is a single-binary Rust CLI that scans a directory for Git repositories and reports their commit and push status. It defaults to the current directory. If the target directory is itself a Git repository, only that repository is checked; otherwise it recursively finds repositories and stops descending when a repository root is found.

Output is a colored plain-text report with `REPO`, `BRANCH`, `COMMITTED`, `PUSHED`, and `DETAIL` columns, followed by a summary (counts, working-tree totals, push-state totals, and lists of dirty or unsynchronized repositories). Every repository stays on one line: when the full five-column table does not fit the output width, `DETAIL` is reduced to warnings/failures and the remote URL (dropping `upstream`/`HEAD`), truncated with an ellipsis, or the `DETAIL` column is hidden; flexible columns are ellipsized and very narrow widths fall back to one compact record per repo. Summary and list lines truncate instead of wrapping. Width comes from `--width N` (minimum 20), otherwise `COLUMNS`/terminal detection when stdout is a terminal; non-terminal output defaults to unconstrained width. Colors auto-disable when stdout is not a terminal, when `TERM=dumb`, or when `NO_COLOR` is set. Exit codes: `0` when everything is clean and synchronized, `1` when uncommitted changes, un-synced branches, or branch warnings exist, and `2` for invalid CLI arguments or an invalid target directory.

`README.md` is a shorter user-facing overview; source behavior is authoritative where details differ (for example, the actual table also includes `REPO` and `BRANCH`).

## Architecture & Data Flow

- Single binary crate: all runtime code lives in `src/main.rs`. There is no library target, no submodule tree, and no third-party dependency; only `std` and external `git` subprocesses are used.
- Main types in `src/main.rs`: `Options` (CLI flags/path/width), `StatusCounts` (staged, unstaged, untracked, conflicts), `PushState` (sync classification), `RepoInfo` (per-repository result), `BranchInfo` (local branch metadata), `Style`/`Span`/`Cell` (structured styled text), and `Rows` (table rendering).
- Processing pipeline:
  1. `parse_args` parses `[OPTIONS] [DIR]` and handles `-h`/`--help` and `-V`/`--version`. Invalid input returns an error to `main`, which prints `gitcheck: <error>` to stderr and exits `2`.
  2. `discover` and `walk` locate repositories. A repository is recognized by an existing `.git` entry or a bare layout (`HEAD`, `objects/`, `refs/`). Traversal stops at each repository root and skips `node_modules`, `target`, `vendor`, and `.cache`.
  3. `collect_infos` calls `inspect_repo` for each repository. Without `--remote`/`--fetch`, inspection is sequential. With either flag, it uses `std::thread::scope` with at most 8 workers, an atomic work index, and mutex-protected result slots to preserve input order.
  4. `inspect_repo` shells out to `git -C <repo>` with `GIT_TERMINAL_PROMPT=0`. It optionally fetches, reads `status --porcelain`, resolves HEAD/branch/upstream, lists local branches and remotes, and computes `PushState`. Offline mode uses cached upstream tracking refs and `HEAD...@{u}` ahead/behind counts. `--remote` uses `git ls-remote --heads <remote>` and also checks other local branches for warnings.
  5. `build_rows` builds structured styled cells and a compact-detail variant; `render_table`/`print_table` keep one line per repo by truncating compact details, hiding `DETAIL`, ellipsizing flexible columns, or falling back to a compact record when needed. `print_summary` truncates summary counts and problem lists to the width. `main` prints the report and summary, then sets the exit code.
- Error handling pattern: CLI errors are returned as `Result`; git subprocess helpers return `Result<String, String>`. Per-repository failures generally become `RepoInfo.notes` or `PushState::Unknown(...)` and do not abort the scan. `git_ok` reduces checks to a boolean and treats failure as `false`.
- Concurrency is synchronous scoped OS threads only. There is no async runtime, DI framework, state-management library, logging/config framework, or Git library binding.

## Key Directories

- `src/` — all implementation (`main.rs`) and inline unit tests.
- Root files — `Cargo.toml`, `Cargo.lock`, `README.md`, `.gitignore`.
- `target/` — generated Cargo build output, ignored by Git.
- There are no `tests/`, `docs/`, `scripts/`, `examples/`, or benchmark directories. All functionality is in `src/main.rs`.

## Development Commands

No repository-defined scripts, Makefile, justfile, or CI workflows exist. Use standard Cargo commands from the repository root:

```sh
cargo check                      # type/borrow check
cargo build                      # debug binary
cargo run -- [OPTIONS] [DIR]     # run from source
cargo test                       # inline unit tests
cargo fmt                        # format (if rustfmt is installed)
cargo clippy                     # lint (if clippy is installed)
cargo build --release            # optimized binary with strip + thin LTO
```

CLI examples:

```sh
cargo run -- ~/Documents/workspace
cargo run -- --remote ~/Documents/workspace
cargo run -- --fetch ~/Documents/workspace
```

## Code Conventions & Common Patterns

- Use Rust 2024 idioms and standard library APIs; keep the crate dependency-free unless a new dependency is clearly necessary.
- Naming follows Rust conventions: `snake_case` functions/variables, `PascalCase` types/enums. Helpers use action prefixes such as `parse_*`, `compare_*`, `sanitize_*`, and `display_*`.
- Keep parsing/formatting logic in small pure helpers (`parse_status`, `parse_ahead_behind`, `parse_ls_remote`, `sanitize_url`, `display_path`, `first_line`) so it remains directly unit-testable.
- All Git interaction goes through `run_git`/`git_ok`: pass explicit `-C <repo>`, disable interactive prompts with `GIT_TERMINAL_PROMPT=0`, and treat stderr as the error detail. Do not invoke a Git library directly.
- Preserve non-fatal per-repository handling: collect notes/warnings in `RepoInfo` rather than aborting the whole scan.
- `sanitize_url` removes credentials from scheme URLs but intentionally leaves SCP-like forms such as `git@host:path` unchanged.
- Output uses structured `Cell`/`Span` text with styles rendered to ANSI only when enabled. Width helpers (`display_width`, `left_ellipsize`, `middle_ellipsize`, `truncate_cell_right`, `fit_detail_cell`) account for CJK wide characters and keep single-line output within the width; style codes never enter width calculations.
- Width detection: `--width N` overrides everything; terminal output uses `COLUMNS`, then `stty size` via `/dev/tty`, then an 80-column fallback. Non-terminal output defaults to unconstrained width unless `--width` is given.
- Concurrency, when needed, uses `std::thread::scope` and preserves result order; avoid introducing async runtimes for this CLI.

## Important Files

- `src/main.rs` — binary entry point, CLI parsing, discovery, Git inspection, push-state logic, formatting, and inline tests. Key functions: `main`, `parse_args`, `discover`, `walk`, `inspect_repo`, `list_branches`, `compare_with_remote`, `build_rows`, `render_table`, `print_table`, `print_summary`, `truncate_cell_right`, `fit_detail_cell`, `display_width`.
- `Cargo.toml` — package metadata (`gitcheck`, version `0.2.0`, edition `2024`, MIT), no dependencies, release profile with `strip = true` and `lto = "thin"`.
- `Cargo.lock` — lockfile (format version 4) containing only the root package.
- `README.md` — Chinese usage documentation, options, output summaries, exit code summary, and CLI examples.
- `.gitignore` — ignores `/target`.

## Runtime/Tooling Preferences

- Toolchain: Cargo with Rust edition `2024`, requiring Rust `1.85+`. No `rust-toolchain.toml` or `.cargo/config.toml` pins a specific version.
- Package manager: Cargo; no external crates are used.
- Runtime dependency: system `git` must be available on `PATH`. `--remote` and `--fetch` require network access; default mode is offline and relies on cached remote-tracking refs.
- No features, build scripts, workspace configuration, formatter/linter configuration, or CI configuration are present.
- Release builds strip symbols and use thin LTO as configured in `Cargo.toml`.

## Testing & QA

- Framework: Rust's built-in test framework (`#[cfg(test)] mod tests` in `src/main.rs`). Run all tests with `cargo test`.
- Inline unit tests cover pure helpers: URL credential stripping, porcelain status parsing, ahead/behind parsing, `ls-remote` parsing, root path display (`display_path`), width parsing, display-width/CJK handling, color emission, ellipsizing/truncation, single-line adaptive table layouts, and push-state summary kinds.
- There are no integration tests, fixtures, temporary Git repositories, mocks, network tests, coverage configuration, or CI checks.
- Prefer adding/updating pure unit tests in `src/main.rs` when changing parsers, URL sanitization, state classification, or display formatting. Keep tests deterministic and independent of external repositories or network access.
