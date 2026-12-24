//! Conversations Claude Code has saved under `~/.claude/projects`. Read only.

use crate::chat::{Chat, Item};
use crate::cli;
use serde_json::Value;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const KEEP: usize = 200;
/// Read from each end of a file to find its title. Files can be over 100 MB.
const PEEK: u64 = 64 * 1024;
/// Read from the end of a file to show its conversation.
const SHOW: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Past {
    pub id: String,
    pub title: String,
    pub folder: PathBuf,
    pub changed: SystemTime,
    file: PathBuf,
}

fn home() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(dir) => Some(PathBuf::from(dir)),
        None => Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join(".claude")),
    }
}

/// The newest conversations whose folder still exists, newest first.
pub fn list() -> Vec<Past> {
    home()
        .map(|h| list_in(&h.join("projects")))
        .unwrap_or_default()
}

fn list_in(projects: &Path) -> Vec<Past> {
    let entries = |dir: &Path| fs::read_dir(dir).into_iter().flatten().flatten();
    let mut files: Vec<_> = entries(projects)
        .flat_map(|project| entries(&project.path()))
        .filter(|f| f.path().extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    files.truncate(KEEP);
    files
        .into_iter()
        .filter_map(|(changed, file)| peek(file, changed))
        .collect()
}

/// Claude Code names a project's folder after its path, with everything but letters and digits as `-`.
fn encoded(folder: &str) -> String {
    let dash = |c: char| if c.is_ascii_alphanumeric() { c } else { '-' };
    folder.chars().map(dash).collect()
}

fn peek(file: PathBuf, changed: SystemTime) -> Option<Past> {
    let mut source = File::open(&file).ok()?;
    let size = source.metadata().ok()?.len();
    let mut bytes = Vec::new();
    source.by_ref().take(PEEK).read_to_end(&mut bytes).ok()?;
    if size > PEEK {
        // Lines cut in half are not valid JSON, so they are skipped below.
        bytes.push(b'\n');
        source
            .seek(SeekFrom::Start(size.saturating_sub(PEEK).max(PEEK)))
            .ok()?;
        source.take(PEEK).read_to_end(&mut bytes).ok()?;
    }
    let project = file.parent()?.file_name()?.to_string_lossy().into_owned();
    let (mut named, mut first, mut last, mut folder) = (None, None, None, None);
    for line in bytes.split(|b| *b == b'\n') {
        let Ok(m) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let text = |key: &str| m[key].as_str().map(str::to_owned);
        named = text("customTitle").or_else(|| text("aiTitle")).or(named);
        last = text("lastPrompt").or(last);
        if first.is_none() && m["type"] == "user" {
            let mut chat = Chat::default();
            chat.replay(&m);
            first = chat.items.into_iter().find_map(|item| match item {
                Item::User(text) => Some(text),
                _ => None,
            });
        }
        // It can only be resumed from the folder it is filed under.
        if let Some(cwd) = text("cwd")
            && (folder.is_none() || encoded(&cwd) == project)
        {
            folder = Some(cwd);
        }
    }
    let title = named.or(first).or(last)?;
    let folder = PathBuf::from(folder?);
    folder.is_dir().then(|| Past {
        id: file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        title: title.trim().lines().next().unwrap_or_default().to_owned(),
        folder,
        changed,
        file,
    })
}

/// Rebuilds the end of a conversation.
// shortcut: messages appear in file order, so turns that were rewound still show; follow `parentUuid` if that confuses anyone.
pub fn load(past: &Past) -> Chat {
    let mut chat = Chat::default();
    chat.session = Some(past.id.clone());
    let read = |chat: &mut Chat| -> std::io::Result<()> {
        let mut file = File::open(&past.file)?;
        let skipped = file.metadata()?.len().saturating_sub(SHOW);
        file.seek(SeekFrom::Start(skipped))?;
        let mut file = BufReader::new(file);
        let mut line = Vec::new();
        if skipped > 0 {
            file.read_until(b'\n', &mut line)?;
            let note = "Earlier messages are not shown. Claude still has them.";
            chat.push(Item::Note(note.to_owned()));
        }
        loop {
            line.clear();
            if file.read_until(b'\n', &mut line)? == 0 {
                return Ok(());
            }
            if let Ok(m) = serde_json::from_slice(&line) {
                chat.replay(&m);
            }
        }
    };
    if let Err(e) = read(&mut chat) {
        chat.push(Item::Note(format!("Could not read this conversation: {e}")));
    }
    if open_elsewhere(&past.id) {
        let note = "This conversation is open in another Claude window. Carry on in only one of them, or messages may get lost.";
        chat.push(Item::Note(note.to_owned()));
    }
    chat
}

/// Whether another running Claude Code has this conversation open.
fn open_elsewhere(id: &str) -> bool {
    let Some(dir) = home() else { return false };
    let files = fs::read_dir(dir.join("sessions"))
        .into_iter()
        .flatten()
        .flatten();
    files.map(|f| f.path()).any(|path| {
        path.extension().is_some_and(|e| e == "json")
            && fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|m| {
                    m["sessionId"] == id
                        && m["pid"]
                            .as_u64()
                            .is_some_and(|pid| cli::is_running(pid as u32))
                })
    })
}

/// "5 min", "3 h" or "2 d" since `then`.
pub fn age(then: SystemTime) -> String {
    let minutes = then.elapsed().unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => "now".to_owned(),
        1..60 => format!("{minutes} min"),
        60..1440 => format!("{} h", minutes / 60),
        _ => format!("{} d", minutes / 1440),
    }
}

/// Deletes what Claude Code saved about a test's own folder.
#[cfg(test)]
impl Past {
    pub fn sample(id: &str, title: &str, folder: &str) -> Self {
        Self {
            id: id.to_owned(),
            title: title.to_owned(),
            folder: PathBuf::from(folder),
            changed: SystemTime::now(),
            file: PathBuf::new(),
        }
    }
}

#[cfg(test)]
pub fn forget(folder: &Path) {
    let name = encoded(folder.to_str().unwrap());
    assert!(name.contains("claude-native-"), "only for test folders");
    let _ = fs::remove_dir_all(home().unwrap().join("projects").join(name));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_files_are_read_from_their_ends() {
        let root =
            std::env::temp_dir().join(format!("claude-native-history-{}", std::process::id()));
        let folder = root.join("work");
        let cwd = folder.to_str().unwrap();
        let project = root.join("projects").join(encoded(cwd));
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&project).unwrap();
        let user = |text: &str| {
            serde_json::json!({"type": "user", "cwd": cwd, "message": {"content": text}})
                .to_string()
        };
        let filler = user(&"x".repeat(100_000));
        let mut lines = vec![user("first question")];
        lines.extend(std::iter::repeat_n(filler, 90));
        lines.push(user("last question"));
        fs::write(project.join("long.jsonl"), lines.join("\n")).unwrap();
        lines.push(r#"{"type":"custom-title","customTitle":"My title"}"#.to_owned());
        fs::write(project.join("named.jsonl"), lines.join("\n")).unwrap();
        fs::write(project.join("empty.jsonl"), "").unwrap();

        let mut found = list_in(&root.join("projects"));
        found.sort_by(|a, b| a.id.cmp(&b.id));
        let titles: Vec<_> = found.iter().map(|p| (&*p.id, &*p.title)).collect();
        assert_eq!(titles, [("long", "first question"), ("named", "My title")]);
        assert_eq!(found[0].folder, folder);

        let chat = load(&found[0]);
        fs::remove_dir_all(&root).unwrap();
        assert!(matches!(&chat.items[0], Item::Note(n) if n.starts_with("Earlier")));
        assert_eq!(chat.items.last(), Some(&Item::User("last question".into())));
        assert_eq!(chat.session.as_deref(), Some("long"));
    }
}
