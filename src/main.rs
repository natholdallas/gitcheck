use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const MIN_OUTPUT_WIDTH: usize = 20;
const DEFAULT_TERMINAL_WIDTH: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    Plain,
    Bold,
    Dim,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    BoldRed,
    BoldYellow,
    BoldCyan,
}

impl Style {
    fn code(self) -> Option<&'static str> {
        match self {
            Style::Plain => None,
            Style::Bold => Some("1"),
            Style::Dim => Some("2"),
            Style::Red => Some("31"),
            Style::Green => Some("32"),
            Style::Yellow => Some("33"),
            Style::Blue => Some("34"),
            Style::Magenta => Some("35"),
            Style::Cyan => Some("36"),
            Style::BoldRed => Some("1;31"),
            Style::BoldYellow => Some("1;33"),
            Style::BoldCyan => Some("1;36"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Span {
    text: String,
    style: Style,
}

impl Span {
    fn new(text: impl Into<String>, style: Style) -> Self {
        Self {
            text: text.into(),
            style,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Cell {
    spans: Vec<Span>,
}

impl Cell {
    fn new() -> Self {
        Self::default()
    }

    fn text(text: impl Into<String>, style: Style) -> Self {
        Self {
            spans: vec![Span::new(text, style)],
        }
    }

    fn push(&mut self, text: impl Into<String>, style: Style) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.spans.last_mut()
            && last.style == style
        {
            last.text.push_str(&text);
            return;
        }
        self.spans.push(Span::new(text, style));
    }

    fn extend_cell(&mut self, other: &Cell) {
        for span in &other.spans {
            self.push(span.text.clone(), span.style);
        }
    }

    fn width(&self) -> usize {
        self.spans
            .iter()
            .map(|span| display_width(&span.text))
            .sum()
    }

    fn is_empty(&self) -> bool {
        self.width() == 0
    }
}

fn render_spans(spans: &[Span], color: bool) -> String {
    let mut out = String::new();
    for span in spans {
        if span.text.is_empty() {
            continue;
        }
        match (color, span.style.code()) {
            (true, Some(code)) => {
                out.push_str("\x1b[");
                out.push_str(code);
                out.push('m');
                out.push_str(&span.text);
                out.push_str("\x1b[0m");
            }
            _ => out.push_str(&span.text),
        }
    }
    out
}

fn char_width(ch: char) -> usize {
    let cp = ch as u32;
    if cp == 0 || cp < 0x20 || cp == 0x7f {
        return 0;
    }
    if matches!(
        cp,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    ) {
        return 0;
    }
    if is_wide_char(cp) { 2 } else { 1 }
}

fn is_wide_char(cp: u32) -> bool {
    matches!(
        cp,
        0x1100..=0x115F
            | 0x2329..=0x232A
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    )
}

fn display_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

fn middle_ellipsize(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width <= 1 {
        return "…".to_string();
    }
    let remaining = max_width - 1;
    let left_budget = remaining / 2;
    let right_budget = remaining - left_budget;
    let chars: Vec<char> = text.chars().collect();

    let mut prefix_end = 0usize;
    let mut used = 0usize;
    while prefix_end < chars.len() {
        let w = char_width(chars[prefix_end]);
        if used + w > left_budget {
            break;
        }
        used += w;
        prefix_end += 1;
    }

    let mut suffix_start = chars.len();
    used = 0;
    while suffix_start > prefix_end {
        let w = char_width(chars[suffix_start - 1]);
        if used + w > right_budget {
            break;
        }
        used += w;
        suffix_start -= 1;
    }

    let prefix: String = chars[..prefix_end].iter().collect();
    let suffix: String = chars[suffix_start..].iter().collect();
    format!("{prefix}…{suffix}")
}

fn left_ellipsize(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width <= 1 {
        return "…".to_string();
    }
    let budget = max_width - 1;
    let chars: Vec<char> = text.chars().collect();
    let mut suffix_start = chars.len();
    let mut used = 0usize;
    while suffix_start > 0 {
        let w = char_width(chars[suffix_start - 1]);
        if used + w > budget {
            break;
        }
        used += w;
        suffix_start -= 1;
    }
    let suffix: String = chars[suffix_start..].iter().collect();
    format!("…{suffix}")
}

fn left_ellipsize_cell(cell: &Cell, max_width: usize) -> Cell {
    if cell.width() <= max_width {
        return cell.clone();
    }
    let text: String = cell.spans.iter().map(|span| span.text.as_str()).collect();
    let style = cell
        .spans
        .first()
        .map(|span| span.style)
        .unwrap_or(Style::Plain);
    Cell::text(left_ellipsize(&text, max_width), style)
}

fn truncate_cell_right(cell: &Cell, max_width: usize) -> Cell {
    if cell.width() <= max_width {
        return cell.clone();
    }
    if max_width == 0 {
        return Cell::new();
    }
    let budget = max_width.saturating_sub(1);
    let mut out = Cell::new();
    let mut used = 0usize;
    let mut truncated = false;
    for span in &cell.spans {
        let mut kept = String::new();
        for ch in span.text.chars() {
            let w = char_width(ch);
            if used + w > budget {
                truncated = true;
                break;
            }
            kept.push(ch);
            used += w;
        }
        if !kept.is_empty() {
            out.push(kept, span.style);
        }
        if truncated {
            break;
        }
    }
    if truncated {
        out.push("…", Style::Dim);
    }
    out
}

fn fit_detail_cell(cell: &Cell, max_width: usize) -> Cell {
    if cell.width() <= max_width {
        return cell.clone();
    }
    if cell.spans.len() == 1 && cell.spans[0].style == Style::Blue {
        return Cell::text(
            middle_ellipsize(&cell.spans[0].text, max_width),
            Style::Blue,
        );
    }
    truncate_cell_right(cell, max_width)
}

struct Options {
    dir: PathBuf,
    remote: bool,
    fetch: bool,
    width: Option<usize>,
}

#[derive(Default, Debug, PartialEq)]
struct StatusCounts {
    staged: usize,
    unstaged: usize,
    untracked: usize,
    conflicts: usize,
}

impl StatusCounts {
    fn is_clean(&self) -> bool {
        self.staged == 0 && self.unstaged == 0 && self.untracked == 0 && self.conflicts == 0
    }
}

#[derive(Debug)]
enum PushState {
    Synced,
    Ahead(usize),
    Behind(usize),
    Diverged,
    NoRemote,
    NoUpstream,
    NotOnRemote,
    DiffOnRemote,
    Unknown(String),
}

impl PushState {
    fn label(&self) -> String {
        match self {
            PushState::Synced => "yes".into(),
            PushState::Ahead(n) => format!("no (ahead {n})"),
            PushState::Behind(n) => format!("no (behind {n})"),
            PushState::Diverged => "no (diverged)".into(),
            PushState::NoRemote => "no (no remote)".into(),
            PushState::NoUpstream => "no (no upstream)".into(),
            PushState::NotOnRemote => "no (branch missing)".into(),
            PushState::DiffOnRemote => "no (differs)".into(),
            PushState::Unknown(e) => format!("? ({e})"),
        }
    }

    fn is_synced(&self) -> bool {
        matches!(self, PushState::Synced)
    }

    fn kind(&self) -> &'static str {
        match self {
            PushState::Synced => "synced",
            PushState::Ahead(_) => "ahead",
            PushState::Behind(_) => "behind",
            PushState::Diverged => "diverged",
            PushState::NoRemote => "no remote",
            PushState::NoUpstream => "no upstream",
            PushState::NotOnRemote => "missing on remote",
            PushState::DiffOnRemote => "differs",
            PushState::Unknown(_) => "unknown",
        }
    }

    fn styled_cell(&self) -> Cell {
        match self {
            PushState::Synced => Cell::text("yes", Style::Green),
            PushState::Unknown(e) => Cell::text(format!("? ({e})"), Style::Yellow),
            _ => match self.label().split_once(' ') {
                Some((status, detail)) => {
                    let mut cell = Cell::new();
                    cell.push(status, Style::Red);
                    cell.push(" ", Style::Plain);
                    cell.push(detail, Style::Yellow);
                    cell
                }
                None => Cell::text(self.label(), Style::Red),
            },
        }
    }
}

struct RepoInfo {
    path: PathBuf,
    bare: bool,
    branch: String,
    upstream: Option<String>,
    head_short: String,
    counts: StatusCounts,
    remote_url: Option<String>,
    push: PushState,
    branch_warnings: Vec<String>,
    notes: Vec<String>,
}

struct BranchInfo {
    name: String,
    upstream: String,
    sha: String,
}

fn main() {
    let opts = match parse_args() {
        Ok(Some(o)) => o,
        Ok(None) => return,
        Err(e) => {
            eprintln!("gitcheck: {e}");
            eprintln!("Try 'gitcheck --help' for more information.");
            std::process::exit(2);
        }
    };

    if !opts.dir.is_dir() {
        eprintln!("gitcheck: not a directory: {}", opts.dir.display());
        std::process::exit(2);
    }

    let (repos, non_git) = discover(&opts.dir);
    let infos = collect_infos(&repos, &opts);

    let stdout_is_tty = std::io::stdout().is_terminal();
    let color = colors_enabled(stdout_is_tty);
    let width = output_width(&opts, stdout_is_tty);
    let rows = build_rows(&opts.dir, &infos, &non_git);
    print_table(&rows, color, width);

    if print_summary(&opts.dir, &infos, &non_git, color, width) {
        std::process::exit(1);
    }
}

fn colors_enabled(stdout_is_tty: bool) -> bool {
    stdout_is_tty
        && env::var_os("NO_COLOR").is_none()
        && env::var("TERM").map(|term| term != "dumb").unwrap_or(true)
}

fn output_width(opts: &Options, stdout_is_tty: bool) -> Option<usize> {
    if let Some(width) = opts.width {
        return Some(width);
    }
    if !stdout_is_tty {
        return None;
    }
    Some(detect_terminal_width().unwrap_or(DEFAULT_TERMINAL_WIDTH))
}

fn detect_terminal_width() -> Option<usize> {
    if let Some(width) = env::var("COLUMNS")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|&width| width >= MIN_OUTPUT_WIDTH)
    {
        return Some(width);
    }
    stty_size()
        .map(|(_, cols)| cols)
        .filter(|&cols| cols >= MIN_OUTPUT_WIDTH)
}

fn stty_size() -> Option<(usize, usize)> {
    let tty = fs::File::open("/dev/tty").ok()?;
    let out = Command::new("stty")
        .arg("size")
        .stdin(Stdio::from(tty))
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut parts = text.split_whitespace();
    let rows = parts.next()?.parse().ok()?;
    let cols = parts.next()?.parse().ok()?;
    Some((rows, cols))
}

fn parse_args() -> Result<Option<Options>, String> {
    let mut dir: Option<PathBuf> = None;
    let mut remote = false;
    let mut fetch = false;
    let mut width = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("gitcheck {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "-r" | "--remote" => remote = true,
            "-f" | "--fetch" => fetch = true,
            "--width" => {
                let Some(value) = args.next() else {
                    return Err("--width requires a value".into());
                };
                width = Some(parse_width(&value)?);
            }
            s if s.starts_with("--width=") => {
                let value = s.strip_prefix("--width=").unwrap_or("");
                width = Some(parse_width(value)?);
            }
            s if s.starts_with('-') && s != "-" => {
                return Err(format!("unknown option: {s}"));
            }
            _ => {
                if dir.is_some() {
                    return Err("unexpected extra argument".into());
                }
                dir = Some(PathBuf::from(arg));
            }
        }
    }
    Ok(Some(Options {
        dir: dir.unwrap_or_else(|| PathBuf::from(".")),
        remote,
        fetch,
        width,
    }))
}

fn parse_width(value: &str) -> Result<usize, String> {
    let width = value
        .parse::<usize>()
        .map_err(|_| format!("invalid width: {value}"))?;
    if width < MIN_OUTPUT_WIDTH {
        return Err(format!("width must be at least {MIN_OUTPUT_WIDTH}"));
    }
    Ok(width)
}

fn print_help() {
    println!(
        "\
Usage: gitcheck [OPTIONS] [DIR]

Scan DIR (default: .) for Git repositories and report commit/push status.
If DIR is itself a Git repository, only that repository is checked; otherwise
subdirectories are scanned recursively and traversal stops at each repository.

Options:
  -r, --remote   compare against live remote branches via git ls-remote
                 and check all local branches (requires network)
  -f, --fetch    run git fetch --prune before checking (requires network)
      --width N  force output width to N columns (minimum 20); --width=N
                 is also accepted. By default width comes from COLUMNS or
                 the terminal when stdout is a TTY; non-TTY output is not
                 width-constrained.
  -h, --help     print this help
  -V, --version  print version

Output columns:
  REPO       repository path relative to DIR
  BRANCH     current branch, or (detached <sha>)
  COMMITTED  yes when the working tree is clean, otherwise change counts
  PUSHED     yes when the branch matches its remote, otherwise the reason
  DETAIL     remote URL, upstream branch, HEAD, notes and branch warnings

Layout:
  Every repository stays on a single line. If the full table does not fit,
  DETAIL is reduced to warnings, failures and the remote URL (dropping
  upstream and HEAD metadata), then truncated with an ellipsis; if space is
  still insufficient the DETAIL column is hidden. Very narrow widths use a
  compact single-line record per repository. Nothing wraps onto new lines.

Summary:
  Repositories, clean and synced repos, dirty repos, unsynced repos, non-git
  directories, working-tree totals, push-state totals and problem lists.

Colors:
  Enabled on a terminal; automatically disabled when output is piped or
  redirected, when TERM=dumb, or when NO_COLOR is set.

Exit status:
  0  all repositories are clean and synchronized
  1  uncommitted changes, unsynchronized branches, or branch warnings exist
  2  invalid arguments or invalid target directory

Without --remote/--fetch, push status is based on cached remote-tracking refs.

Examples:
  gitcheck
  gitcheck ~/Documents/workspace
  gitcheck --help
  gitcheck --version
  gitcheck --remote ~/Documents/workspace
  gitcheck --fetch ~/Documents/workspace
  gitcheck --remote --fetch .
  gitcheck --width 60 ~/Documents/workspace
  gitcheck --width=40 ~/Documents/workspace
  gitcheck ~/Documents/workspace > report.txt
  NO_COLOR=1 gitcheck ~/Documents/workspace | less"
    );
}

fn discover(root: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    if is_git_repo(root) {
        return (vec![root.to_path_buf()], Vec::new());
    }
    let mut repos = Vec::new();
    let mut non_git = Vec::new();
    for child in child_dirs(root) {
        if is_git_repo(&child) {
            repos.push(child);
            continue;
        }
        let before = repos.len();
        walk(&child, &mut repos);
        if repos.len() == before {
            non_git.push(child);
        }
    }
    (repos, non_git)
}

fn walk(dir: &Path, repos: &mut Vec<PathBuf>) {
    for child in child_dirs(dir) {
        if is_git_repo(&child) {
            repos.push(child);
        } else if !skip_dir(&child) {
            walk(&child, repos);
        }
    }
}

fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()) != Some(".git"))
        .collect();
    dirs.sort();
    dirs
}

fn is_git_repo(dir: &Path) -> bool {
    dir.join(".git").exists()
        || (dir.join("HEAD").is_file() && dir.join("objects").is_dir() && dir.join("refs").is_dir())
}

fn skip_dir(dir: &Path) -> bool {
    matches!(
        dir.file_name().and_then(|n| n.to_str()),
        Some("node_modules" | "target" | "vendor" | ".cache")
    )
}

fn collect_infos(repos: &[PathBuf], opts: &Options) -> Vec<RepoInfo> {
    if !opts.remote && !opts.fetch {
        return repos.iter().map(|p| inspect_repo(p, opts)).collect();
    }
    let next = AtomicUsize::new(0);
    let slots: Mutex<Vec<Option<RepoInfo>>> = Mutex::new((0..repos.len()).map(|_| None).collect());
    let workers = repos.len().min(8);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= repos.len() {
                        break;
                    }
                    let info = inspect_repo(&repos[i], opts);
                    slots.lock().unwrap()[i] = Some(info);
                }
            });
        }
    });
    slots
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|o| o.expect("worker did not fill slot"))
        .collect()
}

fn run_git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim_end().to_string();
        if err.is_empty() {
            Err(format!("git {} failed", args.join(" ")))
        } else {
            Err(err)
        }
    }
}

fn git_ok(repo: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn inspect_repo(path: &Path, opts: &Options) -> RepoInfo {
    let mut notes = Vec::new();
    if opts.fetch
        && let Err(e) = run_git(path, &["fetch", "--prune", "--quiet"])
    {
        notes.push(format!("fetch failed: {}", first_line(&e)));
    }

    let bare = !path.join(".git").exists();
    let counts = if bare {
        notes.push("bare repository".into());
        StatusCounts::default()
    } else {
        match run_git(path, &["status", "--porcelain"]) {
            Ok(out) => parse_status(&out),
            Err(e) => {
                notes.push(format!("status failed: {}", first_line(&e)));
                StatusCounts::default()
            }
        }
    };

    let head = run_git(path, &["rev-parse", "HEAD"]).unwrap_or_default();
    let head_short: String = head.chars().take(7).collect();
    let branch_res = run_git(path, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let detached = branch_res.is_err();
    let branch = match branch_res {
        Ok(b) => b,
        Err(_) => {
            let short = run_git(path, &["rev-parse", "--short", "HEAD"])
                .unwrap_or_else(|_| "unknown".into());
            format!("(detached {short})")
        }
    };

    let branches = list_branches(path);
    let remotes = run_git(path, &["remote"])
        .map(|s| {
            s.lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.trim().to_string())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let upstream = branches
        .iter()
        .find(|b| b.name == branch)
        .map(|b| b.upstream.clone())
        .filter(|u| !u.is_empty());

    let primary_remote = upstream
        .as_deref()
        .and_then(|u| u.split_once('/').map(|(r, _)| r.to_string()))
        .or_else(|| {
            if remotes.iter().any(|r| r == "origin") {
                Some("origin".to_string())
            } else {
                remotes.first().cloned()
            }
        });

    let remote_url = primary_remote.as_deref().and_then(|r| {
        run_git(path, &["remote", "get-url", r])
            .ok()
            .map(|u| sanitize_url(&u))
    });

    let mut branch_warnings = Vec::new();
    let push = if head.is_empty() {
        PushState::Unknown("no commits".into())
    } else if let Some(remote) = primary_remote.as_deref() {
        if opts.remote {
            match run_git(path, &["ls-remote", "--heads", remote]) {
                Ok(out) => {
                    let heads = parse_ls_remote(&out);
                    let state = if detached {
                        PushState::Unknown("detached HEAD".into())
                    } else {
                        compare_with_remote(path, &head, &branch, &heads)
                    };
                    for b in branches.iter().filter(|b| b.name != branch) {
                        match heads.get(&b.name) {
                            Some(sha) if *sha == b.sha => {}
                            Some(_) => branch_warnings
                                .push(format!("branch {} differs from remote", b.name)),
                            None => {
                                branch_warnings.push(format!("branch {} not on remote", b.name))
                            }
                        }
                    }
                    state
                }
                Err(e) => PushState::Unknown(format!("remote check failed: {}", first_line(&e))),
            }
        } else if detached {
            PushState::Unknown("detached HEAD".into())
        } else {
            for b in branches
                .iter()
                .filter(|b| b.name != branch && b.upstream.is_empty())
            {
                branch_warnings.push(format!("branch {} has no upstream", b.name));
            }
            if upstream.is_some() {
                match run_git(
                    path,
                    &["rev-list", "--left-right", "--count", "HEAD...@{u}"],
                ) {
                    Ok(out) => match parse_ahead_behind(&out) {
                        Some((0, 0)) => PushState::Synced,
                        Some((a, 0)) => PushState::Ahead(a),
                        Some((0, b)) => PushState::Behind(b),
                        Some((_, _)) => PushState::Diverged,
                        None => PushState::Unknown("cannot parse ahead/behind".into()),
                    },
                    Err(e) => PushState::Unknown(format!("rev-list failed: {}", first_line(&e))),
                }
            } else {
                PushState::NoUpstream
            }
        }
    } else if let Some(up) = &upstream {
        // No remote configured, but an upstream ref somehow exists.
        match run_git(
            path,
            &["rev-list", "--left-right", "--count", "HEAD...@{u}"],
        ) {
            Ok(out) => match parse_ahead_behind(&out) {
                Some((0, 0)) => {
                    let _ = up;
                    PushState::Synced
                }
                Some((a, 0)) => PushState::Ahead(a),
                Some((0, b)) => PushState::Behind(b),
                Some((_, _)) => PushState::Diverged,
                None => PushState::Unknown("cannot parse ahead/behind".into()),
            },
            Err(e) => PushState::Unknown(format!("rev-list failed: {}", first_line(&e))),
        }
    } else {
        PushState::NoRemote
    };

    if opts.remote && detached && !notes.iter().any(|n| n.contains("detached")) {
        branch_warnings.push("detached HEAD".into());
    }

    RepoInfo {
        path: path.to_path_buf(),
        bare,
        branch,
        upstream,
        head_short,
        counts,
        remote_url,
        push,
        branch_warnings,
        notes,
    }
}

fn list_branches(repo: &Path) -> Vec<BranchInfo> {
    let out = run_git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname:short)\t%(upstream:short)\t%(objectname)",
            "refs/heads/",
        ],
    )
    .unwrap_or_default();
    out.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            let mut parts = l.split('\t');
            let name = parts.next()?.to_string();
            let upstream = parts.next().unwrap_or("").to_string();
            let sha = parts.next().unwrap_or("").to_string();
            Some(BranchInfo {
                name,
                upstream,
                sha,
            })
        })
        .collect()
}

fn compare_with_remote(
    repo: &Path,
    head: &str,
    branch: &str,
    heads: &BTreeMap<String, String>,
) -> PushState {
    match heads.get(branch) {
        None => PushState::NotOnRemote,
        Some(sha) if sha == head => PushState::Synced,
        Some(sha) => {
            if !git_ok(repo, &["cat-file", "-e", &format!("{sha}^{{commit}}")]) {
                return PushState::DiffOnRemote;
            }
            if git_ok(repo, &["merge-base", "--is-ancestor", sha, head]) {
                let n = run_git(repo, &["rev-list", "--count", &format!("{sha}..{head}")])
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                PushState::Ahead(n)
            } else if git_ok(repo, &["merge-base", "--is-ancestor", head, sha]) {
                let n = run_git(repo, &["rev-list", "--count", &format!("{head}..{sha}")])
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                PushState::Behind(n)
            } else {
                PushState::Diverged
            }
        }
    }
}

fn parse_status(porcelain: &str) -> StatusCounts {
    let mut c = StatusCounts::default();
    for line in porcelain.lines() {
        if line.len() < 2 {
            continue;
        }
        let b = line.as_bytes();
        let x = b[0] as char;
        let y = b[1] as char;
        if x == '?' && y == '?' {
            c.untracked += 1;
            continue;
        }
        if x == '!' && y == '!' {
            continue;
        }
        let conflict = x == 'U' || y == 'U' || (x == 'D' && y == 'D') || (x == 'A' && y == 'A');
        if conflict {
            c.conflicts += 1;
            continue;
        }
        if matches!(x, 'M' | 'A' | 'D' | 'R' | 'C') {
            c.staged += 1;
        }
        if matches!(y, 'M' | 'A' | 'D' | 'R' | 'C') {
            c.unstaged += 1;
        }
    }
    c
}

fn parse_ahead_behind(out: &str) -> Option<(usize, usize)> {
    let mut it = out.split_whitespace();
    let ahead = it.next()?.parse().ok()?;
    let behind = it.next()?.parse().ok()?;
    Some((ahead, behind))
}

fn parse_ls_remote(out: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in out.lines() {
        let mut it = line.split_whitespace();
        let (Some(sha), Some(reference)) = (it.next(), it.next()) else {
            continue;
        };
        if let Some(name) = reference.strip_prefix("refs/heads/") {
            map.insert(name.to_string(), sha.to_string());
        }
    }
    map
}

fn sanitize_url(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(scheme_end) = raw.find("://") {
        let after = scheme_end + 3;
        let rest = &raw[after..];
        let auth_end = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..auth_end];
        if let Some(at) = authority.rfind('@') {
            let host = &authority[at + 1..];
            return format!("{}{}{}", &raw[..after], host, &rest[auth_end..]);
        }
    }
    raw.to_string()
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").trim().to_string()
}

fn display_path(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    if rel.as_os_str().is_empty() {
        ".".into()
    } else {
        rel.display().to_string()
    }
}

struct Row {
    cells: [Cell; 5],
    compact_detail: Cell,
}

struct Rows {
    headers: [Cell; 5],
    data: Vec<Row>,
}

fn push_detail(detail: &mut Cell, text: &str, style: Style) {
    if let Some(last) = detail.spans.last_mut() {
        last.text.push_str("; ");
    }
    detail.push(text, style);
}

fn build_rows(root: &Path, infos: &[RepoInfo], non_git: &[PathBuf]) -> Rows {
    let headers = [
        Cell::text("REPO", Style::BoldCyan),
        Cell::text("BRANCH", Style::BoldCyan),
        Cell::text("COMMITTED", Style::BoldCyan),
        Cell::text("PUSHED", Style::BoldCyan),
        Cell::text("DETAIL", Style::BoldCyan),
    ];
    let mut data = Vec::new();
    for info in infos {
        let committed = if info.bare {
            Cell::text("n/a", Style::Dim)
        } else if info.counts.is_clean() {
            Cell::text("yes", Style::Green)
        } else {
            let mut parts = Vec::new();
            if info.counts.staged > 0 {
                parts.push(format!("staged={}", info.counts.staged));
            }
            if info.counts.unstaged > 0 {
                parts.push(format!("unstaged={}", info.counts.unstaged));
            }
            if info.counts.untracked > 0 {
                parts.push(format!("untracked={}", info.counts.untracked));
            }
            if info.counts.conflicts > 0 {
                parts.push(format!("conflicts={}", info.counts.conflicts));
            }
            let mut cell = Cell::new();
            cell.push("no", Style::Red);
            cell.push(" ", Style::Plain);
            cell.push(format!("({})", parts.join(" ")), Style::Yellow);
            cell
        };
        let mut detail = Cell::new();
        if let Some(url) = &info.remote_url {
            push_detail(&mut detail, url, Style::Blue);
        }
        if let Some(upstream) = &info.upstream {
            push_detail(&mut detail, &format!("upstream {upstream}"), Style::Dim);
        }
        if !info.head_short.is_empty() {
            push_detail(
                &mut detail,
                &format!("head {}", info.head_short),
                Style::Dim,
            );
        }
        for note in &info.notes {
            let style = if note.contains("failed") {
                Style::Red
            } else {
                Style::Dim
            };
            push_detail(&mut detail, note, style);
        }
        for warning in &info.branch_warnings {
            push_detail(&mut detail, warning, Style::Yellow);
        }

        let mut compact_detail = Cell::new();
        for note in &info.notes {
            if note.contains("failed") {
                push_detail(&mut compact_detail, note, Style::Red);
            }
        }
        for warning in &info.branch_warnings {
            push_detail(&mut compact_detail, warning, Style::Yellow);
        }
        if let Some(url) = &info.remote_url {
            push_detail(&mut compact_detail, url, Style::Blue);
        }
        for note in &info.notes {
            if !note.contains("failed") {
                push_detail(&mut compact_detail, note, Style::Dim);
            }
        }

        data.push(Row {
            cells: [
                Cell::text(display_path(root, &info.path), Style::Bold),
                Cell::text(info.branch.clone(), Style::Magenta),
                committed,
                info.push.styled_cell(),
                detail,
            ],
            compact_detail,
        });
    }
    for dir in non_git {
        data.push(Row {
            cells: [
                Cell::text(display_path(root, dir), Style::Dim),
                Cell::text("-", Style::Dim),
                Cell::text("-", Style::Dim),
                Cell::text("-", Style::Dim),
                Cell::text("not a git repository", Style::Dim),
            ],
            compact_detail: Cell::text("not a git repository", Style::Dim),
        });
    }
    Rows { headers, data }
}

const MIN_REPO_WIDTH: usize = 4;
const MIN_BRANCH_WIDTH: usize = 6;
const MIN_DETAIL_WIDTH: usize = 8;

struct CompactPlan {
    repo_width: usize,
    branch_width: usize,
    detail_width: Option<usize>,
}

fn fit_flex_widths(repo: usize, branch: usize, budget: usize) -> (usize, usize) {
    let mut repo = repo.max(MIN_REPO_WIDTH);
    let mut branch = branch.max(MIN_BRANCH_WIDTH);
    while repo + branch > budget {
        if repo > MIN_REPO_WIDTH && repo >= branch {
            repo -= 1;
        } else if branch > MIN_BRANCH_WIDTH {
            branch -= 1;
        } else if repo > MIN_REPO_WIDTH {
            repo -= 1;
        } else {
            break;
        }
    }
    (repo, branch)
}

fn plan_compact(widths: &[usize], max_detail: usize, width: usize) -> Option<CompactPlan> {
    let status_width = widths[2] + widths[3];
    if max_detail > 0
        && width >= status_width + MIN_REPO_WIDTH + MIN_BRANCH_WIDTH + MIN_DETAIL_WIDTH + 8
    {
        let budget = width - status_width - 8 - MIN_DETAIL_WIDTH;
        let (repo_width, branch_width) = fit_flex_widths(widths[0], widths[1], budget);
        let detail_width = width - status_width - 8 - repo_width - branch_width;
        if detail_width >= MIN_DETAIL_WIDTH {
            return Some(CompactPlan {
                repo_width,
                branch_width,
                detail_width: Some(detail_width),
            });
        }
    }
    let budget = width.saturating_sub(status_width + 6);
    if budget >= MIN_REPO_WIDTH + MIN_BRANCH_WIDTH {
        let (repo_width, branch_width) = fit_flex_widths(widths[0], widths[1], budget);
        return Some(CompactPlan {
            repo_width,
            branch_width,
            detail_width: None,
        });
    }
    None
}

fn render_table_cells(cells: &[Cell], widths: &[usize], color: bool, columns: usize) -> String {
    let mut out = String::new();
    for (index, cell) in cells.iter().take(columns).enumerate() {
        out.push_str(&render_spans(&cell.spans, color));
        if index + 1 < columns {
            let pad = widths[index].saturating_sub(cell.width()) + 2;
            out.extend(std::iter::repeat_n(' ', pad));
        }
    }
    out.trim_end().to_string()
}

fn render_separator(widths: &[usize], color: bool, columns: usize) -> String {
    let sep: Vec<String> = widths
        .iter()
        .take(columns)
        .map(|width| "-".repeat(*width))
        .collect();
    render_spans(&[Span::new(sep.join("  "), Style::Dim)], color)
}

fn render_full_table(rows: &Rows, widths: &[usize], color: bool) -> Vec<String> {
    let mut lines = vec![
        render_table_cells(&rows.headers, widths, color, 5),
        render_separator(widths, color, 5),
    ];
    for row in &rows.data {
        lines.push(render_table_cells(&row.cells, widths, color, 5));
    }
    lines
}

fn render_compact_table(
    rows: &Rows,
    widths: &[usize],
    plan: &CompactPlan,
    color: bool,
) -> Vec<String> {
    let columns = if plan.detail_width.is_some() { 5 } else { 4 };
    let render_widths = [
        plan.repo_width,
        plan.branch_width,
        widths[2],
        widths[3],
        plan.detail_width.unwrap_or(0),
    ];
    let mut lines = vec![
        render_table_cells(&rows.headers, &render_widths, color, columns),
        render_separator(&render_widths, color, columns),
    ];
    for row in &rows.data {
        let mut cells = [
            left_ellipsize_cell(&row.cells[0], plan.repo_width),
            truncate_cell_right(&row.cells[1], plan.branch_width),
            row.cells[2].clone(),
            row.cells[3].clone(),
            Cell::new(),
        ];
        if let Some(width) = plan.detail_width {
            cells[4] = fit_detail_cell(&row.compact_detail, width);
        }
        lines.push(render_table_cells(&cells, &render_widths, color, columns));
    }
    lines
}

fn join_cells(cells: &[&Cell]) -> Cell {
    let mut out = Cell::new();
    for (index, cell) in cells.iter().enumerate() {
        if index > 0 {
            out.push(" ", Style::Plain);
        }
        out.extend_cell(cell);
    }
    out
}

fn render_narrow_table(rows: &Rows, color: bool, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let header_refs: Vec<&Cell> = rows.headers.iter().collect();
    let header = join_cells(&header_refs);
    let header = truncate_cell_right(&header, width);
    lines.push(render_spans(&header.spans, color));
    for row in &rows.data {
        let mut parts: Vec<&Cell> = row.cells.iter().take(4).collect();
        if !row.compact_detail.is_empty() {
            parts.push(&row.compact_detail);
        }
        let line = join_cells(&parts);
        let line = truncate_cell_right(&line, width);
        lines.push(render_spans(&line.spans, color));
    }
    lines
}

fn render_table(rows: &Rows, color: bool, width: Option<usize>) -> Vec<String> {
    let mut widths: Vec<usize> = rows.headers.iter().map(Cell::width).collect();
    for row in &rows.data {
        for (index, cell) in row.cells.iter().enumerate() {
            widths[index] = widths[index].max(cell.width());
        }
    }
    let Some(width) = width else {
        return render_full_table(rows, &widths, color);
    };
    let full_width = widths.iter().sum::<usize>() + 2 * widths.len().saturating_sub(1);
    if width >= full_width {
        return render_full_table(rows, &widths, color);
    }
    let max_detail = rows
        .data
        .iter()
        .map(|row| row.compact_detail.width())
        .max()
        .unwrap_or(0);
    if let Some(plan) = plan_compact(&widths, max_detail, width) {
        return render_compact_table(rows, &widths, &plan, color);
    }
    render_narrow_table(rows, color, width)
}

fn print_table(rows: &Rows, color: bool, width: Option<usize>) {
    for line in render_table(rows, color, width) {
        println!("{line}");
    }
}

fn print_cell_truncated(cell: &Cell, color: bool, width: Option<usize>) {
    if cell.is_empty() {
        return;
    }
    let rendered = match width {
        Some(width) if cell.width() > width => {
            render_spans(&truncate_cell_right(cell, width).spans, color)
        }
        _ => render_spans(&cell.spans, color),
    };
    println!("{rendered}");
}

fn push_count_item(cell: &mut Cell, count: usize, label: &str, style: Style, first: bool) {
    if !first {
        cell.push(" · ", Style::Plain);
    }
    cell.push(
        count.to_string(),
        if count > 0 { style } else { Style::Dim },
    );
    cell.push(" ", Style::Plain);
    cell.push(label, Style::Plain);
}

fn print_summary(
    root: &Path,
    infos: &[RepoInfo],
    non_git: &[PathBuf],
    color: bool,
    width: Option<usize>,
) -> bool {
    let dirty: Vec<&RepoInfo> = infos.iter().filter(|r| !r.counts.is_clean()).collect();
    let not_pushed: Vec<&RepoInfo> = infos
        .iter()
        .filter(|r| !r.push.is_synced() || !r.branch_warnings.is_empty())
        .collect();
    let clean_synced = infos
        .iter()
        .filter(|r| r.counts.is_clean() && r.push.is_synced() && r.branch_warnings.is_empty())
        .count();

    let repo_word = if infos.len() == 1 { "repo" } else { "repos" };
    let non_git_word = if non_git.len() == 1 {
        "directory"
    } else {
        "directories"
    };

    let mut summary = Cell::new();
    summary.push("Summary:", Style::BoldCyan);
    summary.push(" ", Style::Plain);
    summary.push(infos.len().to_string(), Style::Cyan);
    summary.push(format!(" {repo_word}"), Style::Plain);
    summary.push(" · ", Style::Plain);
    summary.push(
        format!("{clean_synced} clean and synced"),
        if clean_synced == 0 {
            Style::Dim
        } else {
            Style::Green
        },
    );
    summary.push(" · ", Style::Plain);
    summary.push(
        format!("{} with uncommitted changes", dirty.len()),
        if dirty.is_empty() {
            Style::Dim
        } else {
            Style::Yellow
        },
    );
    summary.push(" · ", Style::Plain);
    summary.push(
        format!("{} not fully pushed", not_pushed.len()),
        if not_pushed.is_empty() {
            Style::Dim
        } else {
            Style::Red
        },
    );
    summary.push(" · ", Style::Plain);
    summary.push(
        format!("{} non-git {non_git_word}", non_git.len()),
        Style::Dim,
    );

    println!();
    print_cell_truncated(&summary, color, width);

    if !dirty.is_empty() {
        let mut total = StatusCounts::default();
        for r in &dirty {
            total.staged += r.counts.staged;
            total.unstaged += r.counts.unstaged;
            total.untracked += r.counts.untracked;
            total.conflicts += r.counts.conflicts;
        }
        let mut line = Cell::new();
        line.push("Working tree:", Style::Bold);
        line.push(" ", Style::Plain);
        push_count_item(&mut line, total.staged, "staged", Style::Cyan, true);
        push_count_item(&mut line, total.unstaged, "unstaged", Style::Yellow, false);
        push_count_item(
            &mut line,
            total.untracked,
            "untracked",
            Style::Magenta,
            false,
        );
        push_count_item(&mut line, total.conflicts, "conflicts", Style::Red, false);
        line.push(" (", Style::Plain);
        line.push(
            format!(
                "{} dirty repo{}",
                dirty.len(),
                if dirty.len() == 1 { "" } else { "s" }
            ),
            Style::Dim,
        );
        line.push(")", Style::Plain);
        print_cell_truncated(&line, color, width);
    }

    if !infos.is_empty() {
        const KINDS: [(&str, Style); 9] = [
            ("synced", Style::Green),
            ("ahead", Style::Yellow),
            ("behind", Style::Yellow),
            ("diverged", Style::Red),
            ("no remote", Style::Yellow),
            ("no upstream", Style::Yellow),
            ("missing on remote", Style::Red),
            ("differs", Style::Red),
            ("unknown", Style::Yellow),
        ];
        let mut line = Cell::new();
        line.push("Push:", Style::Bold);
        line.push(" ", Style::Plain);
        let mut first = true;
        for (kind, style) in KINDS {
            let count = infos.iter().filter(|r| r.push.kind() == kind).count();
            if count == 0 {
                continue;
            }
            if !first {
                line.push(" · ", Style::Plain);
            }
            line.push(count.to_string(), style);
            line.push(format!(" {kind}"), Style::Plain);
            first = false;
        }
        print_cell_truncated(&line, color, width);
    }

    if !dirty.is_empty() {
        let mut line = Cell::new();
        line.push("Uncommitted", Style::BoldYellow);
        line.push(" ", Style::Plain);
        line.push(format!("({}): ", dirty.len()), Style::Yellow);
        for (index, r) in dirty.iter().enumerate() {
            if index > 0 {
                line.push(", ", Style::Plain);
            }
            line.push(display_path(root, &r.path), Style::Yellow);
        }
        print_cell_truncated(&line, color, width);
    }

    if !not_pushed.is_empty() {
        let mut line = Cell::new();
        line.push("Not fully pushed", Style::BoldRed);
        line.push(" ", Style::Plain);
        line.push(format!("({}): ", not_pushed.len()), Style::Red);
        for (index, r) in not_pushed.iter().enumerate() {
            if index > 0 {
                line.push(", ", Style::Plain);
            }
            line.push(display_path(root, &r.path), Style::Red);
        }
        print_cell_truncated(&line, color, width);
    }

    !dirty.is_empty() || !not_pushed.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_url_strips_credentials() {
        assert_eq!(
            sanitize_url("https://user:token@github.com/org/repo.git"),
            "https://github.com/org/repo.git"
        );
        assert_eq!(
            sanitize_url("https://ghp_secret@github.com/org/repo"),
            "https://github.com/org/repo"
        );
        assert_eq!(
            sanitize_url("ssh://git@github.com/org/repo.git"),
            "ssh://github.com/org/repo.git"
        );
        assert_eq!(
            sanitize_url("git@github.com:org/repo.git"),
            "git@github.com:org/repo.git"
        );
        assert_eq!(
            sanitize_url("https://github.com/org/repo.git"),
            "https://github.com/org/repo.git"
        );
    }

    #[test]
    fn parse_status_counts_index_worktree_untracked_conflicts() {
        let porcelain = "\
M  staged.rs
 M unstaged.rs
MM both.rs
A  added.rs
D  deleted.rs
?? new.txt
UU conflict.rs
DD dd.rs
R  old.rs -> new.rs
";
        let c = parse_status(porcelain);
        assert_eq!(
            c,
            StatusCounts {
                staged: 5,
                unstaged: 2,
                untracked: 1,
                conflicts: 2
            }
        );
        assert!(parse_status("").is_clean());
    }

    #[test]
    fn parse_ahead_behind_reads_left_right_counts() {
        assert_eq!(parse_ahead_behind("3\t1"), Some((3, 1)));
        assert_eq!(parse_ahead_behind("0 0"), Some((0, 0)));
        assert_eq!(parse_ahead_behind("garbage"), None);
    }

    #[test]
    fn parse_ls_remote_maps_branch_shas() {
        let out = "\
aaa\trefs/heads/main
bbb\trefs/heads/feat/x
ccc\trefs/tags/v1
";
        let map = parse_ls_remote(out);
        assert_eq!(map.get("main").map(String::as_str), Some("aaa"));
        assert_eq!(map.get("feat/x").map(String::as_str), Some("bbb"));
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn display_path_uses_dot_for_root() {
        let root = Path::new("/tmp/ws");
        assert_eq!(display_path(root, Path::new("/tmp/ws")), ".");
        assert_eq!(display_path(root, Path::new("/tmp/ws/a/b")), "a/b");
    }

    #[test]
    fn display_width_counts_wide_chars() {
        assert_eq!(display_width("plain"), 5);
        assert_eq!(display_width("中文"), 4);
        assert_eq!(display_width("a中"), 3);
    }

    #[test]
    fn render_spans_applies_ansi_only_when_enabled() {
        let spans = [Span::new("yes", Style::Green)];
        assert_eq!(render_spans(&spans, false), "yes");
        assert_eq!(render_spans(&spans, true), "\x1b[32myes\x1b[0m");
    }

    #[test]
    fn parse_width_validates_minimum() {
        assert_eq!(parse_width("80"), Ok(80));
        assert!(parse_width("19").is_err());
        assert!(parse_width("abc").is_err());
    }

    #[test]
    fn truncate_cell_right_and_fit_detail_keep_width() {
        let mut cell = Cell::new();
        cell.push("hello ", Style::Red);
        cell.push("world", Style::Blue);
        let truncated = truncate_cell_right(&cell, 8);
        assert_eq!(render_spans(&truncated.spans, false), "hello w…");
        assert_eq!(truncated.width(), 8);

        let url = Cell::text(
            "https://github.com/acme/very/long/repository.git",
            Style::Blue,
        );
        let fitted = fit_detail_cell(&url, 20);
        let text = render_spans(&fitted.spans, false);
        assert!(display_width(&text) <= 20);
        assert!(text.contains('…'));
        assert!(text.ends_with(".git"));
    }

    #[test]
    fn ellipsize_keeps_url_prefix_and_path_tail() {
        let url = "https://github.com/acme/api.git";
        let mid = middle_ellipsize(url, 20);
        assert!(display_width(&mid) <= 20);
        assert!(mid.starts_with("https://"));
        assert!(mid.ends_with(".git"));

        let path = "group/subgroup/very-long-repo-name";
        let tail = left_ellipsize(path, 15);
        assert!(display_width(&tail) <= 15);
        assert!(tail.starts_with('…'));
        assert!(tail.ends_with("repo-name"));
    }

    fn sample_rows() -> Rows {
        let mut detail = Cell::new();
        push_detail(
            &mut detail,
            "https://github.com/acme/very/long/repository.git",
            Style::Blue,
        );
        push_detail(&mut detail, "upstream origin/main", Style::Dim);
        push_detail(&mut detail, "head 1a2b3c4", Style::Dim);

        let mut compact_detail = Cell::new();
        push_detail(
            &mut compact_detail,
            "https://github.com/acme/very/long/repository.git",
            Style::Blue,
        );

        Rows {
            headers: [
                Cell::text("REPO", Style::BoldCyan),
                Cell::text("BRANCH", Style::BoldCyan),
                Cell::text("COMMITTED", Style::BoldCyan),
                Cell::text("PUSHED", Style::BoldCyan),
                Cell::text("DETAIL", Style::BoldCyan),
            ],
            data: vec![
                Row {
                    cells: [
                        Cell::text("api", Style::Bold),
                        Cell::text("main", Style::Magenta),
                        Cell::text("yes", Style::Green),
                        Cell::text("yes", Style::Green),
                        detail,
                    ],
                    compact_detail,
                },
                Row {
                    cells: [
                        Cell::text("notes", Style::Dim),
                        Cell::text("-", Style::Dim),
                        Cell::text("-", Style::Dim),
                        Cell::text("-", Style::Dim),
                        Cell::text("not a git repository", Style::Dim),
                    ],
                    compact_detail: Cell::text("not a git repository", Style::Dim),
                },
            ],
        }
    }

    #[test]
    fn render_table_stays_single_line_per_repo() {
        let rows = sample_rows();

        let wide = render_table(&rows, false, Some(240));
        assert_eq!(wide.len(), 4);
        assert!(wide[0].contains("DETAIL"));
        assert!(wide.iter().any(|line| line.contains("head 1a2b3c4")));
        assert!(wide.iter().all(|line| display_width(line) <= 240));

        let compact_with_detail = render_table(&rows, false, Some(80));
        assert_eq!(compact_with_detail.len(), 4);
        assert!(compact_with_detail[0].contains("DETAIL"));
        assert!(
            compact_with_detail
                .iter()
                .all(|line| display_width(line) <= 80)
        );
        assert!(compact_with_detail.iter().any(|line| line.contains('…')));
        assert!(
            !compact_with_detail
                .iter()
                .any(|line| line.contains("upstream"))
        );
        assert!(
            !compact_with_detail
                .iter()
                .any(|line| line.contains("head "))
        );

        let compact_without_detail = render_table(&rows, false, Some(40));
        assert_eq!(compact_without_detail.len(), 4);
        assert!(!compact_without_detail[0].contains("DETAIL"));
        assert!(
            compact_without_detail
                .iter()
                .all(|line| display_width(line) <= 40)
        );

        let narrow = render_table(&rows, false, Some(24));
        assert_eq!(narrow.len(), 3);
        assert!(narrow.iter().all(|line| display_width(line) <= 24));
    }

    #[test]
    fn push_states_map_to_summary_kinds() {
        assert_eq!(PushState::Synced.kind(), "synced");
        assert_eq!(PushState::Ahead(2).kind(), "ahead");
        assert_eq!(PushState::Behind(1).kind(), "behind");
        assert_eq!(PushState::Diverged.kind(), "diverged");
        assert_eq!(PushState::NoRemote.kind(), "no remote");
        assert_eq!(PushState::NoUpstream.kind(), "no upstream");
        assert_eq!(PushState::NotOnRemote.kind(), "missing on remote");
        assert_eq!(PushState::DiffOnRemote.kind(), "differs");
        assert_eq!(PushState::Unknown("x".into()).kind(), "unknown");
    }
}
