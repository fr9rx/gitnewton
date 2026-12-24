//! The list of repos that were opened lately, newest first: one folder per line.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

const MOST: usize = 12;

/// Where the list is kept.
pub fn default_file() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").or_else(|| std::env::var_os("XDG_CONFIG_HOME"))?;
    Some(PathBuf::from(base).join("gitnewton").join("recent.txt"))
}

/// Folders that are gone are left out.
pub fn load(file: &Path) -> Vec<PathBuf> {
    let text = fs::read_to_string(file).unwrap_or_default();
    let folders = text
        .lines()
        .filter(|line| !line.is_empty())
        .map(PathBuf::from);
    folders.filter(|folder| folder.is_dir()).collect()
}

/// Puts a folder at the top of the list.
pub fn remember(file: &Path, folder: &Path) -> io::Result<()> {
    let mut folders = load(file);
    folders.retain(|other| other != folder);
    folders.insert(0, folder.to_owned());
    folders.truncate(MOST);
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let lines: String = folders
        .iter()
        .map(|folder| format!("{}\n", folder.display()))
        .collect();
    // Written beside it first, so a crash can't leave half a list.
    let temporary = file.with_extension("new");
    fs::write(&temporary, lines)?;
    fs::rename(&temporary, file)
}
