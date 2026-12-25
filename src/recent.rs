//! Recently opened folders, one per line in `%APPDATA%\nimblet\recent.txt`.

use std::path::{Path, PathBuf};
use std::{fs, io};

const KEEP: usize = 8;

/// The app's own folder.
pub fn home() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("nimblet"))
}

/// Keeps what was saved before the app was renamed.
pub fn move_in() {
    if let Some(home) = home().filter(|h| !h.exists()) {
        // There is usually nothing to move.
        let _ = fs::rename(home.with_file_name("claude-native"), home);
    }
}

fn file() -> Option<PathBuf> {
    Some(home()?.join("recent.txt"))
}

/// Newest first, without folders that are gone.
pub fn load() -> Vec<PathBuf> {
    let text = file()
        .and_then(|f| fs::read_to_string(f).ok())
        .unwrap_or_default();
    text.lines()
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .collect()
}

pub fn save(folders: &[PathBuf]) -> io::Result<()> {
    let file = file().ok_or(io::ErrorKind::NotFound)?;
    fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
    let lines: Vec<_> = folders.iter().map(|p| p.to_string_lossy()).collect();
    fs::write(file, lines.join("\n"))
}

/// Moves `folder` to the front.
pub fn add(folders: &mut Vec<PathBuf>, folder: &Path) {
    folders.retain(|p| !p.as_os_str().eq_ignore_ascii_case(folder.as_os_str()));
    folders.insert(0, folder.to_owned());
    folders.truncate(KEEP);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_a_folder_moves_it_to_the_front() {
        let mut list = Vec::new();
        for i in 0..KEEP + 2 {
            add(&mut list, Path::new(&format!(r"C:\p{i}")));
        }
        assert_eq!(list.len(), KEEP);
        add(&mut list, Path::new(r"c:\P5"));
        assert_eq!(list[0], Path::new(r"c:\P5"));
        assert_eq!(list.len(), KEEP);
    }
}
