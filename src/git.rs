use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::error::PidgesError;
use crate::fsutil::is_link_like;
use crate::names;

const MAX_GIT_ERROR_STDERR: usize = 2000;
const MAX_COMMIT_SUBJECT: usize = 160;

/// A local Git repository that records the history of the knowledge-base worktree.
pub struct GitKb {
    worktree: PathBuf,
    git_dir: PathBuf,
    store_root: PathBuf,
    hooks_dir: PathBuf,
}

impl GitKb {
    pub fn open(store_root: &Path) -> Result<Self, PidgesError> {
        ensure_git_available()?;
        let worktree = store_root.join("kb");
        let git_dir = worktree.join(".git");

        match fs::symlink_metadata(&git_dir) {
            Ok(metadata) => {
                if is_link_like(&metadata) || !metadata.is_dir() {
                    return Err(PidgesError::git(format!(
                        "{} must be a real directory, not a symlink, junction, or .git file",
                        git_dir.display()
                    )));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let output = base_command(store_root, &worktree)
                    .args([
                        "-c",
                        "commit.gpgsign=false",
                        "-c",
                        "core.autocrlf=false",
                        "-c",
                        "gc.auto=0",
                        "init",
                        "--quiet",
                        "--template=",
                    ])
                    .output()
                    .map_err(|error| PidgesError::git(format!("cannot run git init: {error}")))?;
                if !output.status.success() {
                    return Err(git_output_error("git init failed", &output));
                }
            }
            Err(error) => {
                return Err(PidgesError::git(format!(
                    "cannot inspect {}: {error}",
                    git_dir.display()
                )))
            }
        }

        let metadata = fs::symlink_metadata(&git_dir).map_err(|error| {
            PidgesError::git(format!("cannot inspect {}: {error}", git_dir.display()))
        })?;
        if is_link_like(&metadata) || !metadata.is_dir() {
            return Err(PidgesError::git(format!(
                "{} must be a real directory, not a symlink, junction, or .git file",
                git_dir.display()
            )));
        }

        let hooks_dir = git_dir.join("pidges-hooks");
        fs::create_dir_all(&hooks_dir).map_err(|error| {
            PidgesError::git(format!(
                "cannot create the empty hooks directory {}: {error}",
                hooks_dir.display()
            ))
        })?;
        let hooks_metadata = fs::symlink_metadata(&hooks_dir).map_err(|error| {
            PidgesError::git(format!(
                "cannot inspect the hooks directory {}: {error}",
                hooks_dir.display()
            ))
        })?;
        if is_link_like(&hooks_metadata) || !hooks_metadata.is_dir() {
            return Err(PidgesError::git(format!(
                "{} must be a real directory",
                hooks_dir.display()
            )));
        }

        let git = Self {
            worktree,
            git_dir,
            store_root: store_root.to_path_buf(),
            hooks_dir,
        };
        git.write_excludes()?;
        git.verify_top_level()?;
        git.check_fatal()?;
        git.import_if_needed()?;
        Ok(git)
    }

    fn command(&self) -> Command {
        let mut command = base_command(&self.store_root, &self.worktree);
        command
            .arg("-c")
            .arg("commit.gpgsign=false")
            .arg("-c")
            .arg("core.autocrlf=false")
            .arg("-c")
            .arg("gc.auto=0")
            .arg("-c")
            .arg(format!("core.hooksPath={}", self.hooks_dir.display()));
        command
    }

    fn run(&self, args: &[&str]) -> Result<Output, PidgesError> {
        self.command()
            .args(args)
            .output()
            .map_err(|error| PidgesError::git(format!("cannot run git: {error}")))
    }

    fn run_checked(&self, context: &str, args: &[&str]) -> Result<Output, PidgesError> {
        let output = self.run(args)?;
        if !output.status.success() {
            return Err(git_output_error(context, &output));
        }
        Ok(output)
    }

    fn verify_top_level(&self) -> Result<(), PidgesError> {
        let output = self.run_checked(
            "git rev-parse --show-toplevel failed",
            &["rev-parse", "--show-toplevel"],
        )?;
        let reported = String::from_utf8_lossy(&output.stdout);
        let reported = dunce::canonicalize(reported.trim()).map_err(|error| {
            PidgesError::git(format!(
                "cannot resolve the Git top level reported by git: {error}"
            ))
        })?;
        let expected = dunce::canonicalize(&self.worktree).map_err(|error| {
            PidgesError::git(format!(
                "cannot resolve the knowledge-base worktree {}: {error}",
                self.worktree.display()
            ))
        })?;
        if reported != expected {
            return Err(PidgesError::git(format!(
                "Git repository top level is {}, but the knowledge base is {}; refusing to use a parent or foreign repository",
                reported.display(),
                expected.display()
            )));
        }
        Ok(())
    }

    fn write_excludes(&self) -> Result<(), PidgesError> {
        let info = self.git_dir.join("info");
        fs::create_dir_all(&info).map_err(|error| {
            PidgesError::git(format!("cannot create {}: {error}", info.display()))
        })?;
        let metadata = fs::symlink_metadata(&info).map_err(|error| {
            PidgesError::git(format!("cannot inspect {}: {error}", info.display()))
        })?;
        if is_link_like(&metadata) || !metadata.is_dir() {
            return Err(PidgesError::git(format!(
                "{} must be a real directory",
                info.display()
            )));
        }

        let path = info.join("exclude");
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if is_link_like(&metadata) || !metadata.is_file() {
                    return Err(PidgesError::git(format!(
                        "{} must be a regular file",
                        path.display()
                    )));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(PidgesError::git(format!(
                    "cannot inspect {}: {error}",
                    path.display()
                )))
            }
        }
        let mut content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                return Err(PidgesError::git(format!(
                    "cannot read {}: {error}",
                    path.display()
                )))
            }
        };
        if !content.lines().any(|line| line.trim() == ".pidges-*.tmp") {
            if !content.is_empty() && !content.ends_with('\n') {
                content.push('\n');
            }
            content.push_str("# pidges temporary files\n.pidges-*.tmp\n");
            fs::write(&path, content).map_err(|error| {
                PidgesError::git(format!("cannot write {}: {error}", path.display()))
            })?;
        }
        Ok(())
    }

    fn head_exists(&self) -> Result<bool, PidgesError> {
        let output = self.run(&["rev-parse", "--quiet", "--verify", "HEAD"])?;
        if output.status.success() {
            return Ok(true);
        }
        if output.status.code() == Some(1) {
            return Ok(false);
        }
        Err(git_output_error("git rev-parse HEAD failed", &output))
    }

    fn import_if_needed(&self) -> Result<(), PidgesError> {
        if self.head_exists()? {
            return Ok(());
        }
        let paths = collect_valid_md_paths(&self.worktree)?;
        if paths.is_empty() {
            return Ok(());
        }
        self.commit_paths("pidges: import existing knowledge base", &paths, None)
    }

    /// Read-only check for interrupted Git states that must be repaired before
    /// any mutation. Called at startup and under the KB lock before writes.
    pub fn check_fatal(&self) -> Result<(), PidgesError> {
        self.check_fatal_files()?;
        let status = self.status()?;
        if status.iter().any(|entry| entry.unmerged) {
            return Err(PidgesError::git(
                "unmerged Git entries exist; repair the repository before mutating knowledge",
            ));
        }
        Ok(())
    }

    /// Cheap, process-free fatal-state check for merge, rebase and lock markers.
    pub fn check_fatal_files(&self) -> Result<(), PidgesError> {
        for state in [
            "index.lock",
            "MERGE_HEAD",
            "REBASE_HEAD",
            "CHERRY_PICK_HEAD",
        ] {
            let path = self.git_dir.join(state);
            match fs::symlink_metadata(&path) {
                Ok(_) => {
                    return Err(PidgesError::git(format!(
                        "interrupted Git state detected at {}; repair the repository before mutating knowledge",
                        path.display()
                    )))
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(PidgesError::git(format!(
                        "cannot inspect {}: {error}",
                        path.display()
                    )))
                }
            }
        }
        for state in ["rebase-merge", "rebase-apply"] {
            let path = self.git_dir.join(state);
            match fs::symlink_metadata(&path) {
                Ok(_) => {
                    return Err(PidgesError::git(format!(
                        "interrupted Git state detected at {}; repair the repository before mutating knowledge",
                        path.display()
                    )))
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(PidgesError::git(format!(
                        "cannot inspect {}: {error}",
                        path.display()
                    )))
                }
            }
        }
        Ok(())
    }

    fn status(&self) -> Result<Vec<GitStatusEntry>, PidgesError> {
        let output = self.run_checked(
            "git status failed",
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--no-renames",
            ],
        )?;
        Ok(parse_status(&output.stdout))
    }

    pub fn recover_dirty_entries(&self, exclude: Option<&str>) -> Result<(), PidgesError> {
        let status = self.status()?;
        if status.iter().any(|entry| entry.unmerged) {
            return Err(PidgesError::git(
                "unmerged Git entries exist; repair the repository before mutating knowledge",
            ));
        }
        let mut changed = BTreeSet::new();
        for entry in status {
            if Some(entry.path.as_str()) == exclude {
                continue;
            }
            if is_valid_kb_relative_path(&entry.path) {
                changed.insert(entry.path);
            }
        }
        if changed.is_empty() {
            return Ok(());
        }
        let paths: Vec<String> = changed.into_iter().collect();
        self.commit_paths(
            "pidges: recover uncommitted knowledge changes",
            &paths,
            None,
        )
    }

    pub fn commit_put(
        &self,
        relative_path: &str,
        sent_by: &str,
        subject: &str,
        updated_at: &str,
    ) -> Result<(), PidgesError> {
        let reference = relative_path.strip_suffix(".md").unwrap_or(relative_path);
        let message = format!(
            "pidges: put kb/{reference} by {sent_by}: {}",
            sanitise_subject(subject)
        );
        self.commit_paths(
            &message,
            &[relative_path.to_string()],
            Some((sent_by, updated_at)),
        )
    }

    pub fn commit_delete(&self, relative_path: &str) -> Result<(), PidgesError> {
        let reference = relative_path.strip_suffix(".md").unwrap_or(relative_path);
        self.commit_paths(
            &format!("pidges: delete kb/{reference}"),
            &[relative_path.to_string()],
            None,
        )
    }

    fn commit_paths(
        &self,
        message: &str,
        paths: &[String],
        author: Option<(&str, &str)>,
    ) -> Result<(), PidgesError> {
        if paths.is_empty() {
            return Ok(());
        }
        let staged = self.stage_paths(paths)?;
        if staged.is_empty() {
            return Ok(());
        }

        let mut commit = self.command();
        commit.args([
            "commit",
            "--quiet",
            "--no-verify",
            "--cleanup=verbatim",
            "--only",
            "-F",
            "-",
        ]);
        apply_identity(&mut commit, author);
        commit.arg("--");
        for path in &staged {
            commit.arg(path);
        }
        commit
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = commit
            .spawn()
            .map_err(|error| PidgesError::git(format!("cannot run git commit: {error}")))?;
        let mut write_error = None;
        if let Some(mut stdin) = child.stdin.take() {
            if let Err(error) = stdin
                .write_all(message.as_bytes())
                .and_then(|()| stdin.write_all(b"\n"))
            {
                if error.kind() != std::io::ErrorKind::BrokenPipe {
                    write_error = Some(error);
                }
            }
        }
        let output = child
            .wait_with_output()
            .map_err(|error| PidgesError::git(format!("cannot wait for git commit: {error}")))?;
        if !output.status.success() {
            return Err(git_output_error("git commit failed", &output));
        }
        if let Some(error) = write_error {
            return Err(PidgesError::git(format!(
                "cannot send git commit message: {error}"
            )));
        }
        Ok(())
    }

    /// Stages paths that still exist, stages deletions of tracked files, and
    /// returns only paths with staged changes. Missing untracked paths are
    /// ignored because they have no history to record.
    fn stage_paths(&self, paths: &[String]) -> Result<Vec<String>, PidgesError> {
        let mut existing = Vec::new();
        let mut missing = Vec::new();
        for path in paths {
            let full = self.worktree.join(path);
            match fs::symlink_metadata(&full) {
                Ok(metadata) if is_link_like(&metadata) || !metadata.is_file() => continue,
                Ok(_) => existing.push(path.clone()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    missing.push(path.clone())
                }
                Err(error) => {
                    return Err(PidgesError::git(format!(
                        "cannot inspect {}: {error}",
                        full.display()
                    )))
                }
            }
        }
        if existing.is_empty() && missing.is_empty() {
            return Ok(Vec::new());
        }

        if !existing.is_empty() {
            let mut add = self.command();
            add.args(["add", "--"]);
            for path in &existing {
                add.arg(path);
            }
            let output = add
                .output()
                .map_err(|error| PidgesError::git(format!("cannot run git add: {error}")))?;
            if !output.status.success() {
                return Err(git_output_error("git add failed", &output));
            }
        }

        for path in &missing {
            if self.path_in_index(path)? {
                let output = self.run(&["rm", "--cached", "--", path]).map_err(|error| {
                    PidgesError::git(format!("cannot stage deletion of {path}: {error}"))
                })?;
                if !output.status.success() {
                    return Err(git_output_error(
                        &format!("cannot stage deletion of {path}"),
                        &output,
                    ));
                }
            }
        }

        self.staged_paths(&existing, &missing)
    }

    fn path_in_index(&self, path: &str) -> Result<bool, PidgesError> {
        let output = self.run(&["ls-files", "--error-unmatch", "--", path])?;
        Ok(output.status.success())
    }

    fn staged_paths(
        &self,
        existing: &[String],
        missing: &[String],
    ) -> Result<Vec<String>, PidgesError> {
        let mut diff = self.command();
        diff.args(["diff", "--cached", "--name-only", "-z", "--"]);
        for path in existing.iter().chain(missing.iter()) {
            diff.arg(path);
        }
        let output = diff
            .output()
            .map_err(|error| PidgesError::git(format!("cannot run git diff: {error}")))?;
        if !output.status.success() {
            return Err(git_output_error("git diff --cached failed", &output));
        }
        Ok(parse_nul_paths(&output.stdout))
    }
}

fn ensure_git_available() -> Result<(), PidgesError> {
    let output = Command::new("git").arg("--version").output();
    match output {
        Ok(output) if output.status.success() => Ok(()),
        _ => Err(PidgesError::git(
            "Git history is enabled by default, but the git executable is unavailable. \
             Install Git or start pidges with --no-git (or set PIDGES_NO_GIT=1).",
        )),
    }
}

fn base_command(store_root: &Path, worktree: &Path) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(worktree);
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            command.env_remove(key);
        }
    }
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", null_device())
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_CEILING_DIRECTORIES", store_root)
        .env("GIT_OPTIONAL_LOCKS", "0");
    command
}

fn null_device() -> &'static str {
    if cfg!(windows) {
        "NUL"
    } else {
        "/dev/null"
    }
}

fn apply_identity(command: &mut Command, author: Option<(&str, &str)>) {
    let (name, date) = author.unwrap_or(("pidges", ""));
    command
        .env("GIT_AUTHOR_NAME", name)
        .env("GIT_AUTHOR_EMAIL", format!("{name}@pidges.local"))
        .env("GIT_COMMITTER_NAME", "pidges")
        .env("GIT_COMMITTER_EMAIL", "pidges@pidges.local");
    if !date.is_empty() {
        command.env("GIT_AUTHOR_DATE", date);
    }
}

fn git_output_error(context: &str, output: &Output) -> PidgesError {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr.trim();
    let detail = if stderr.is_empty() {
        format!("exit status {}", output.status)
    } else {
        truncate_text(stderr, MAX_GIT_ERROR_STDERR)
    };
    PidgesError::git(format!("{context}: {detail}"))
}

fn truncate_text(text: &str, maximum: usize) -> String {
    if text.len() <= maximum {
        return text.to_string();
    }
    let mut end = maximum;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &text[..end])
}

fn sanitise_subject(subject: &str) -> String {
    let collapsed = subject.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return "untitled".to_string();
    }
    if collapsed.chars().count() <= MAX_COMMIT_SUBJECT {
        return collapsed;
    }
    let mut truncated: String = collapsed.chars().take(MAX_COMMIT_SUBJECT - 3).collect();
    truncated.push_str("...");
    truncated
}

fn parse_nul_paths(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .filter_map(|path| std::str::from_utf8(path).ok().map(str::to_owned))
        .collect()
}

struct GitStatusEntry {
    path: String,
    unmerged: bool,
}

fn parse_status(bytes: &[u8]) -> Vec<GitStatusEntry> {
    let fields: Vec<&[u8]> = bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
        .collect();
    let mut entries = Vec::new();
    let mut index = 0;
    while index < fields.len() {
        let record = fields[index];
        index += 1;
        if record.len() < 4 {
            continue;
        }
        let x = record[0];
        let y = record[1];
        let path = String::from_utf8_lossy(&record[3..]).to_string();
        entries.push(GitStatusEntry {
            path,
            unmerged: matches!(
                (x, y),
                (b'D', b'D')
                    | (b'A', b'U')
                    | (b'U', b'D')
                    | (b'U', b'A')
                    | (b'D', b'U')
                    | (b'A', b'A')
                    | (b'U', b'U')
            ),
        });
    }
    entries
}

fn is_valid_kb_relative_path(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
        return false;
    }
    if names::validate_name("knowledge destination name", parts[0]).is_err() {
        return false;
    }
    let Some(key) = parts[1].strip_suffix(".md") else {
        return false;
    };
    names::validate_name("knowledge key", key).is_ok()
}

fn collect_valid_md_paths(worktree: &Path) -> Result<Vec<String>, PidgesError> {
    let mut paths = Vec::new();
    let destinations = match fs::read_dir(worktree) {
        Ok(destinations) => destinations,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(paths),
        Err(error) => {
            return Err(PidgesError::git(format!(
                "cannot list {}: {error}",
                worktree.display()
            )))
        }
    };
    for destination in destinations {
        let destination = match destination {
            Ok(destination) => destination,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(PidgesError::git(format!(
                    "cannot list {}: {error}",
                    worktree.display()
                )))
            }
        };
        let metadata = match fs::symlink_metadata(destination.path()) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(PidgesError::git(format!(
                    "cannot inspect {}: {error}",
                    destination.path().display()
                )))
            }
        };
        if is_link_like(&metadata) || !metadata.is_dir() {
            continue;
        }
        let Some(destination_name) = destination.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if names::validate_name("knowledge destination name", &destination_name).is_err() {
            continue;
        }
        let keys = match fs::read_dir(destination.path()) {
            Ok(keys) => keys,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(PidgesError::git(format!(
                    "cannot list {}: {error}",
                    destination.path().display()
                )))
            }
        };
        for key in keys {
            let key = match key {
                Ok(key) => key,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::git(format!(
                        "cannot list {}: {error}",
                        destination.path().display()
                    )))
                }
            };
            let metadata = match fs::symlink_metadata(key.path()) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(PidgesError::git(format!(
                        "cannot inspect {}: {error}",
                        key.path().display()
                    )))
                }
            };
            if is_link_like(&metadata) || !metadata.is_file() {
                continue;
            }
            let Some(file_name) = key.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(key_name) = file_name.strip_suffix(".md") else {
                continue;
            };
            if names::validate_name("knowledge key", key_name).is_err() {
                continue;
            }
            paths.push(format!("{destination_name}/{file_name}"));
        }
    }
    paths.sort();
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_content_does_not_create_an_empty_commit() {
        let available = Command::new("git")
            .arg("--version")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false);
        if !available {
            return;
        }

        let directory = tempfile::TempDir::new().unwrap();
        let store = directory.path().join("store");
        let kb = store.join("kb");
        fs::create_dir_all(kb.join("java")).unwrap();
        let git = GitKb::open(&store).unwrap();
        let path = kb.join("java").join("one.md");
        fs::write(&path, "content").unwrap();

        let paths = vec!["java/one.md".to_string()];
        git.commit_paths("pidges: first", &paths, None).unwrap();
        let before = commit_count(&kb);
        git.commit_paths("pidges: second", &paths, None).unwrap();
        assert_eq!(commit_count(&kb), before);
    }

    fn commit_count(kb: &Path) -> usize {
        let output = Command::new("git")
            .arg("-C")
            .arg(kb)
            .args(["rev-list", "--all", "--count"])
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse()
            .unwrap()
    }
}
