//! How the user has organized their conversations: names, pins, groups and the archive.
//!
//! Kept in `%APPDATA%\claude-native\chats.json`. Claude Code's own files are never changed.

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::{fs, io};

/// What the user has said about one conversation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub name: String,
    pub group: String,
    pub pinned: bool,
    pub archived: bool,
}

impl Note {
    /// The user's name for the conversation, or its own title.
    pub fn title<'a>(&'a self, own: &'a str) -> &'a str {
        if self.name.is_empty() {
            own
        } else {
            &self.name
        }
    }
}

static NOTHING: Note = Note {
    name: String::new(),
    group: String::new(),
    pinned: false,
    archived: false,
};

#[derive(Default)]
pub struct Shelf {
    /// Without a file, as in tests, nothing is saved.
    file: Option<PathBuf>,
    /// By the conversation's id.
    notes: BTreeMap<String, Note>,
    /// Sections that are not in their usual state. Only the archive is usually folded.
    toggled: BTreeSet<String>,
    /// Why the last change could not be saved.
    pub problem: Option<String>,
}

pub const ARCHIVE: &str = "archive";

impl Shelf {
    pub fn load() -> Self {
        let folder = std::env::var_os("APPDATA").map(PathBuf::from);
        Self::at(folder.map(|f| f.join(r"claude-native\chats.json")))
    }

    fn at(file: Option<PathBuf>) -> Self {
        let mut shelf = Self {
            file,
            ..Self::default()
        };
        let read = shelf.read();
        shelf.report(read);
        shelf
    }

    pub fn note(&self, id: Option<&str>) -> &Note {
        id.and_then(|id| self.notes.get(id)).unwrap_or(&NOTHING)
    }

    pub fn folded(&self, section: &str) -> bool {
        self.toggled.contains(section) != (section == ARCHIVE)
    }

    pub fn fold(&mut self, section: String) {
        self.change(|shelf| {
            if !shelf.toggled.remove(&section) {
                shelf.toggled.insert(section);
            }
        });
    }

    pub fn set(&mut self, id: String, mut note: Note) {
        self.change(|shelf| {
            note.group = shelf.spelled(&note.group, None);
            shelf.notes.insert(id, note);
        });
    }

    /// Renames a group, or takes it apart if `new` is empty.
    pub fn regroup(&mut self, old: &str, new: &str) {
        self.change(|shelf| {
            let new = shelf.spelled(new, Some(old));
            for note in shelf.notes.values_mut().filter(|n| n.group == old) {
                note.group.clone_from(&new);
            }
        });
    }

    /// `group` as an existing group other than `except` spells it, so "work" joins "Work".
    fn spelled(&self, group: &str, except: Option<&str>) -> String {
        let mut groups = self.notes.values().map(|n| n.group.as_str());
        let same = |g: &&str| Some(*g) != except && g.to_lowercase() == group.trim().to_lowercase();
        groups.find(same).unwrap_or(group.trim()).to_owned()
    }

    /// Another window may have saved since, so its changes are read first.
    fn change(&mut self, edit: impl FnOnce(&mut Self)) {
        let read = self.read();
        edit(self);
        self.notes.retain(|_, note| *note != NOTHING);
        // A file that cannot be read is left alone: it may hold everything the user has set.
        let saved = read.and_then(|()| self.write());
        self.report(saved);
    }

    fn report(&mut self, result: io::Result<()>) {
        let file = self.file.as_deref().unwrap_or(Path::new("")).display();
        self.problem = result.err().map(|e| format!("{file}: {e}"));
    }

    fn read(&mut self) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let bytes = match fs::read(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            bytes => bytes?,
        };
        let all: Value = serde_json::from_slice(&bytes)?;
        let (Some(chats), Some(toggled)) = (all["chats"].as_object(), all["toggled"].as_array())
        else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        let note = |v: &Value| Note {
            name: v["name"].as_str().unwrap_or_default().to_owned(),
            group: v["group"].as_str().unwrap_or_default().to_owned(),
            pinned: v["pinned"] == true,
            archived: v["archived"] == true,
        };
        self.notes = chats.iter().map(|(id, v)| (id.clone(), note(v))).collect();
        let sections = toggled.iter().filter_map(Value::as_str);
        self.toggled = sections.map(str::to_owned).collect();
        Ok(())
    }

    fn write(&self) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let chat = |(id, n): (&String, &Note)| {
            let note = json!({
                "name": n.name, "group": n.group, "pinned": n.pinned, "archived": n.archived,
            });
            (id.clone(), note)
        };
        let chats: Map<String, Value> = self.notes.iter().map(chat).collect();
        let all = json!({"chats": chats, "toggled": self.toggled});
        fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
        // Written next to it first, so that a crash cannot leave half a file.
        let new = file.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&new, format!("{all:#}"))?;
        fs::rename(&new, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(group: &str) -> Note {
        Note {
            group: group.to_owned(),
            ..Note::default()
        }
    }

    #[test]
    fn changes_are_kept_and_shared_between_windows() {
        let folder =
            std::env::temp_dir().join(format!("claude-native-shelf-{}", std::process::id()));
        let file = folder.join("chats.json");
        let open = || Shelf::at(Some(file.clone()));
        let (mut one, mut two) = (open(), open());
        one.set("a".to_owned(), note("Work"));
        two.set("b".to_owned(), note(" work "));
        two.fold(ARCHIVE.to_owned());
        let mut three = open();
        assert_eq!(three.note(Some("a")).group, "Work");
        assert_eq!(three.note(Some("b")).group, "Work", "one group, not two");
        assert!(!three.folded(ARCHIVE) && !three.folded("open"));
        three.regroup("Work", "work");
        assert_eq!(open().note(Some("b")).group, "work", "only its case");
        three.regroup("work", "");
        assert!(open().notes.is_empty());

        for broken in ["{\"chats\": {\"a\"", "[]"] {
            fs::write(&file, broken).unwrap();
            let mut shelf = open();
            assert!(shelf.problem.is_some());
            shelf.set("a".to_owned(), note("New"));
            assert!(shelf.problem.is_some());
            assert_eq!(fs::read_to_string(&file).unwrap(), broken, "left alone");
        }
        fs::remove_dir_all(folder).unwrap();
    }
}
