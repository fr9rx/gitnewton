//! The uninstaller. It removes only what the installer made. `--quiet` asks nothing.
#![windows_subsystem = "windows"]

use std::{env, fs, io::ErrorKind, path::Path, process};

use anyhow::{Context as _, Result};
use gitnewton_setup::{APP, KEY_NAME, Places, UNINSTALL, UNINSTALL_KEYS, ask, is_quiet, report};
use windows_registry::CURRENT_USER;

fn main() -> Result<()> {
    report(run(), "gitnewton couldn't be removed")
}

fn run() -> Result<()> {
    let places = Places::find()?;
    if !is_quiet() {
        let answer = ask(
            "Remove gitnewton?",
            "Your repos stay as they are. The list of recent repos and the sound setting are \
             kept for next time.",
            Some("Remove"),
            "Cancel",
            None,
        )?;
        if !answer.is_yes {
            return Ok(());
        }
    }
    // First, because this is what fails while gitnewton is open: then nothing is gone yet.
    remove(&places.folder.join(APP)).context("Close gitnewton if it's open, then try again")?;
    remove(&places.start_menu)?;
    remove(&places.desktop)?;

    // A running program can't be deleted, but it can move. Windows clears the temp folder.
    let temp = env::temp_dir();
    env::set_current_dir(&temp)?;
    let old = temp.join(format!("gitnewton-uninstall-{}.exe", process::id()));
    fs::rename(places.folder.join(UNINSTALL), old).context("The uninstaller couldn't be moved")?;
    // Only an empty folder goes: anything else in it isn't ours.
    let _ = fs::remove_dir(&places.folder);
    CURRENT_USER
        .open(UNINSTALL_KEYS)?
        .remove_tree(KEY_NAME)
        .context("gitnewton couldn't be taken off the list of apps")?;
    if !is_quiet() {
        ask("gitnewton is removed", "", None, "Close", None)?;
    }
    Ok(())
}

fn remove(file: &Path) -> Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(error).with_context(|| format!("{} couldn't be removed", file.display()))
        }
        _ => Ok(()),
    }
}
