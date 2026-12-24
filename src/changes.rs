//! What has changed in a folder since its last git commit.

use crate::tool::{Line, Mark};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// Most of a diff that is read, and most of a new file.
const DIFF_LIMIT: u64 = 4 * 1024 * 1024;
const FILE_LIMIT: u64 = 256 * 1024;
const LINE_LIMIT: usize = 1000;
/// Git's name for a commit with nothing in it, for repositories without one.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

#[derive(Debug, PartialEq)]
pub struct Changed {
    pub path: String,
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<Line>,
    pub open: bool,
}

impl Changed {
    fn new(path: String) -> Self {
        Self {
            path,
            added: 0,
            removed: 0,
            lines: Vec::new(),
            open: true,
        }
    }

    fn push(&mut self, mark: Mark, text: &str) {
        match mark {
            Mark::Added => self.added += 1,
            Mark::Removed => self.removed += 1,
            Mark::Plain | Mark::Note => {}
        }
        let text = text.trim_end_matches('\r').replace('\t', "    ");
        self.lines
            .push((mark, text.chars().take(LINE_LIMIT).collect()));
    }
}

/// Runs git without letting the repository's own settings start other programs.
/// The branch checked out in `folder`, read from git's own file because starting git is slow.
pub fn branch(folder: &Path) -> Option<String> {
    let git = folder.ancestors().map(|f| f.join(".git"));
    let mut git = git.into_iter().find(|g| g.exists())?;
    if git.is_file() {
        // A worktree or submodule keeps a pointer to the real place.
        let text = std::fs::read_to_string(&git).ok()?;
        git = git.parent()?.join(text.strip_prefix("gitdir:")?.trim());
    }
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    Some(head.trim().strip_prefix("ref: refs/heads/")?.to_owned())
}

fn git(folder: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut child = Command::new("git")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(["-c", "core.quotePath=false"])
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Could not run git: {e}"))?;
    let mut out = Vec::new();
    let stdout = child.stdout.take().expect("stdout is piped");
    let read = stdout.take(DIFF_LIMIT).read_to_end(&mut out);
    if out.len() as u64 == DIFF_LIMIT {
        // Enough to show. Git would otherwise wait for someone to read the rest.
        let _ = child.kill();
        let _ = child.wait();
        return Ok(out);
    }
    let end = child.wait_with_output().map_err(|e| e.to_string())?;
    read.map_err(|e| e.to_string())?;
    if end.status.success() {
        Ok(out)
    } else {
        Err(String::from_utf8_lossy(&end.stderr).trim().to_owned())
    }
}

pub fn load(folder: &Path) -> Result<Vec<Changed>, String> {
    let root = git(folder, &["rev-parse", "--show-toplevel"]).map_err(|e| {
        if e.contains("not a git repository") {
            "This folder is not a git repository, so there is nothing to compare with.".to_owned()
        } else {
            e
        }
    })?;
    let root = Path::new(String::from_utf8_lossy(&root).trim_end()).to_owned();
    let base = match git(&root, &["rev-parse", "--verify", "--quiet", "HEAD"]) {
        Ok(_) => "HEAD",
        Err(_) => EMPTY_TREE,
    };
    let diff = git(
        &root,
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            base,
            "--",
        ],
    )?;
    let mut files = parse(&String::from_utf8_lossy(&diff));
    let new = git(&root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    for path in String::from_utf8_lossy(&new).split_terminator('\0') {
        files.push(untracked(&root, path));
    }
    Ok(files)
}

fn untracked(root: &Path, path: &str) -> Changed {
    let mut file = Changed::new(path.to_owned());
    let mut bytes = Vec::new();
    let opened = std::fs::File::open(root.join(path));
    let read = opened.and_then(|f| f.take(FILE_LIMIT).read_to_end(&mut bytes));
    if read.is_err() {
        file.push(Mark::Note, "Could not be read");
    } else if bytes.contains(&0) {
        file.push(Mark::Note, "Binary file");
    } else {
        for line in String::from_utf8_lossy(&bytes).lines() {
            file.push(Mark::Added, line);
        }
        if bytes.len() as u64 == FILE_LIMIT {
            file.push(Mark::Note, "The rest of this file is not shown");
        }
    }
    file
}

fn parse(diff: &str) -> Vec<Changed> {
    let mut files: Vec<Changed> = Vec::new();
    // Lines left in the current hunk, old and new, so that content is never taken for a heading.
    let (mut old, mut new) = (0usize, 0usize);
    for line in diff.split_terminator('\n') {
        if let Some(rest) = line.strip_prefix("diff --git ")
            && (old, new) == (0, 0)
        {
            let path = rest.rsplit_once(" b/").map_or(rest, |(_, path)| path);
            files.push(Changed::new(path.trim_end_matches('"').to_owned()));
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if (old, new) != (0, 0) {
            let (mark, text) = match line.as_bytes().first() {
                Some(b'+') => (Mark::Added, &line[1..]),
                Some(b'-') => (Mark::Removed, &line[1..]),
                Some(b'\\') => continue,
                _ => (Mark::Plain, line.get(1..).unwrap_or_default()),
            };
            old = old.saturating_sub(usize::from(mark != Mark::Added));
            new = new.saturating_sub(usize::from(mark != Mark::Removed));
            file.push(mark, text);
        } else if let Some(range) = line.strip_prefix("@@ -") {
            let count = |part: &str| match part.split_once(',') {
                Some((_, n)) => n.parse().unwrap_or(0),
                None => 1,
            };
            let mut parts = range.split(' ');
            old = parts.next().map_or(0, count);
            new = parts.next().map_or(0, count);
            file.push(Mark::Note, line);
        } else if line.starts_with("Binary files") {
            file.push(Mark::Note, "Binary file");
        } else if [
            "deleted file",
            "rename from",
            "rename to",
            "old mode",
            "new mode",
        ]
        .iter()
        .any(|note| line.starts_with(note))
        {
            file.push(Mark::Note, line);
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn diffs_are_split_by_file_and_lookalike_lines_stay_content() {
        let diff = "diff --git a/one.txt b/one.txt\nindex 1..2 100644\n--- a/one.txt\n+++ b/one.txt\n@@ -1,3 +1,3 @@\n same\n--- old\n+++ new\n+diff --git a/x b/x\n-gone\n\\ No newline at end of file\ndiff --git a/two b.png b/two b.png\nBinary files a/two b.png and b/two b.png differ\n";
        let files = parse(diff);
        assert_eq!(files.len(), 2);
        assert_eq!((files[0].added, files[0].removed), (2, 2));
        assert!(files[0].lines.contains(&(Mark::Removed, "-- old".into())));
        assert_eq!(files[1].path, "two b.png");
        assert_eq!(files[1].lines, [(Mark::Note, "Binary file".into())]);
    }

    #[test]
    fn a_real_repository_shows_edits_and_new_files() {
        let dir = std::env::temp_dir().join(format!("claude-native-git-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(load(&dir).unwrap_err().contains("not a git repository"));
        git(&dir, &["init", "-q", "-b", "feature/x"]).unwrap();
        let below = dir.join("src");
        fs::create_dir(&below).unwrap();
        assert_eq!(branch(&below).as_deref(), Some("feature/x"));
        fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        git(&dir, &["add", "."]).unwrap();
        // Before the first commit everything counts as added.
        assert_eq!(load(&dir).unwrap()[0].added, 2);
        let me = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        git(&dir, &[&me[..], &["commit", "-qm", "x"]].concat()).unwrap();
        assert_eq!(load(&dir).unwrap(), []);
        fs::write(dir.join("a.txt"), "one\n2\n").unwrap();
        fs::write(dir.join("ünew.txt"), "hello\n").unwrap();
        let files = load(&dir).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        let short: Vec<_> = files
            .iter()
            .map(|f| (&*f.path, f.added, f.removed))
            .collect();
        assert_eq!(short, [("a.txt", 1, 1), ("ünew.txt", 1, 0)]);
    }
}
