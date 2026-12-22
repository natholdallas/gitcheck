use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Options {
    dir: PathBuf,
    remote: bool,
    fetch: bool,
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
}

struct RepoInfo {
    path: PathBuf,
    bare: bool,
    branch: String,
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

    let rows = build_rows(&opts.dir, &infos, &non_git);
    print_table(&rows);

    let dirty: Vec<&RepoInfo> = infos.iter().filter(|r| !r.counts.is_clean()).collect();
    let not_pushed: Vec<&RepoInfo> = infos
        .iter()
        .filter(|r| !r.push.is_synced() || !r.branch_warnings.is_empty())
        .collect();

    println!();
    println!(
        "Summary: {} repos, {} clean and synced, {} with uncommitted changes, {} not fully pushed, {} non-git director{}",
        infos.len(),
        infos
            .iter()
            .filter(|r| r.counts.is_clean() && r.push.is_synced() && r.branch_warnings.is_empty())
            .count(),
        dirty.len(),
        not_pushed.len(),
        non_git.len(),
        if non_git.len() == 1 { "y" } else { "ies" }
    );
    if !dirty.is_empty() {
        println!(
            "Uncommitted: {}",
            dirty
                .iter()
                .map(|r| display_path(&opts.dir, &r.path))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if !not_pushed.is_empty() {
        println!(
            "Not fully pushed: {}",
            not_pushed
                .iter()
                .map(|r| display_path(&opts.dir, &r.path))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    if !dirty.is_empty() || !not_pushed.is_empty() {
        std::process::exit(1);
    }
}

fn parse_args() -> Result<Option<Options>, String> {
    let mut dir: Option<PathBuf> = None;
    let mut remote = false;
    let mut fetch = false;
    for arg in env::args().skip(1) {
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
    }))
}

fn print_help() {
    println!(
        "\
Usage: gitcheck [OPTIONS] [DIR]

Scan DIR (default: .) for Git repositories and report commit/push status.

Options:
  -r, --remote   compare against live remote branches via git ls-remote
                 and check all local branches (requires network)
  -f, --fetch    run git fetch --prune before checking (requires network)
  -h, --help     print this help
  -V, --version  print version

Without --remote/--fetch, push status is based on cached remote-tracking refs."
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

struct Rows {
    headers: [String; 5],
    data: Vec<[String; 5]>,
}

fn build_rows(root: &Path, infos: &[RepoInfo], non_git: &[PathBuf]) -> Rows {
    let headers = [
        "REPO".to_string(),
        "BRANCH".to_string(),
        "COMMITTED".to_string(),
        "PUSHED".to_string(),
        "DETAIL".to_string(),
    ];
    let mut data = Vec::new();
    for info in infos {
        let committed = if info.bare {
            "n/a".to_string()
        } else if info.counts.is_clean() {
            "yes".to_string()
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
            format!("no ({})", parts.join(" "))
        };
        let mut detail = Vec::new();
        if let Some(url) = &info.remote_url {
            detail.push(url.clone());
        }
        detail.extend(info.notes.iter().cloned());
        detail.extend(info.branch_warnings.iter().cloned());
        data.push([
            display_path(root, &info.path),
            info.branch.clone(),
            committed,
            info.push.label(),
            detail.join("; "),
        ]);
    }
    for dir in non_git {
        data.push([
            display_path(root, dir),
            "-".into(),
            "-".into(),
            "-".into(),
            "not a git repository".into(),
        ]);
    }
    Rows { headers, data }
}

fn print_table(rows: &Rows) {
    let mut widths: Vec<usize> = rows.headers.iter().map(|h| h.chars().count()).collect();
    for row in &rows.data {
        for (i, cell) in row.iter().enumerate() {
            if i < widths.len() {
                widths[i] = widths[i].max(cell.chars().count());
            }
        }
    }
    let line = |cells: &[String]| {
        let mut out = String::new();
        for (i, cell) in cells.iter().enumerate() {
            let w = widths[i];
            if i == cells.len() - 1 {
                out.push_str(cell);
            } else {
                out.push_str(cell);
                out.extend(std::iter::repeat_n(' ', w - cell.chars().count() + 2));
            }
        }
        out.trim_end().to_string()
    };
    println!("{}", line(&rows.headers));
    let sep: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
    println!("{}", sep.join("  "));
    for row in &rows.data {
        println!("{}", line(row));
    }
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
}
