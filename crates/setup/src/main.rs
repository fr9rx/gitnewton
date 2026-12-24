//! The installer. It holds gitnewton and its uninstaller, and installs them for the current
//! user, so Windows doesn't ask for an administrator. `--quiet` installs without questions.
#![windows_subsystem = "windows"]

use std::{fs, path::Path, process::Command};

use anyhow::{Context as _, Result, ensure};
use gitnewton_setup::{APP, KEY_NAME, Places, UNINSTALL, UNINSTALL_KEYS, ask, is_quiet, report};
use windows::{
    Win32::{
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            IPersistFile,
        },
        UI::Shell::{IShellLinkW, ShellLink},
    },
    core::{HSTRING, Interface as _},
};
use windows_registry::CURRENT_USER;

static APP_BYTES: &[u8] = include_bytes!(env!("GITNEWTON_APP_FILE"));
static UNINSTALL_BYTES: &[u8] = include_bytes!(env!("GITNEWTON_UNINSTALL_FILE"));
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> Result<()> {
    report(run(), "gitnewton couldn't be installed")
}

fn run() -> Result<()> {
    ensure!(
        !APP_BYTES.is_empty() && !UNINSTALL_BYTES.is_empty(),
        "This installer is empty. Make it with scripts/build-installer.ps1."
    );
    let places = Places::find()?;
    let mut on_desktop = true;
    if !is_quiet() {
        let answer = ask(
            &format!("Install gitnewton {VERSION}?"),
            &format!(
                "It goes in {} and in the Start menu, for your account only.",
                places.folder.display()
            ),
            Some("Install"),
            "Cancel",
            Some("Put a shortcut on the desktop"),
        )?;
        if !answer.is_yes {
            return Ok(());
        }
        on_desktop = answer.is_checked;
    }
    install(&places, on_desktop)?;
    if !is_quiet() {
        let answer = ask(
            "gitnewton is installed",
            "You can find it in the Start menu.",
            Some("Open gitnewton"),
            "Close",
            None,
        )?;
        if answer.is_yes {
            Command::new(places.folder.join(APP))
                .spawn()
                .context("gitnewton couldn't be opened")?;
        }
    }
    Ok(())
}

fn install(places: &Places, on_desktop: bool) -> Result<()> {
    let folder = &places.folder;
    fs::create_dir_all(folder).with_context(|| format!("{} couldn't be made", folder.display()))?;
    let app = folder.join(APP);
    let uninstall = folder.join(UNINSTALL);
    replace(&app, APP_BYTES).context("Close gitnewton if it's open, then try again")?;
    replace(&uninstall, UNINSTALL_BYTES)?;

    // SAFETY: called once, before any other use of COM on this thread.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    make_shortcut(&places.start_menu, &app)?;
    if on_desktop {
        make_shortcut(&places.desktop, &app)?;
    }

    let command = format!("\"{}\"", uninstall.display());
    let key = CURRENT_USER.create(format!(r"{UNINSTALL_KEYS}\{KEY_NAME}"))?;
    key.set_string("DisplayName", "gitnewton")?;
    key.set_string("DisplayVersion", VERSION)?;
    key.set_string("Publisher", "gitnewton")?;
    key.set_string("DisplayIcon", app.display().to_string())?;
    key.set_string("InstallLocation", folder.display().to_string())?;
    key.set_string("UninstallString", &command)?;
    key.set_string("QuietUninstallString", format!("{command} --quiet"))?;
    let size = (APP_BYTES.len() + UNINSTALL_BYTES.len()) / 1024;
    key.set_u32("EstimatedSize", size as u32)?;
    key.set_u32("NoModify", 1)?;
    key.set_u32("NoRepair", 1)?;
    Ok(())
}

/// Writes beside the file first, so a failure never leaves half a program behind.
fn replace(file: &Path, bytes: &[u8]) -> Result<()> {
    let new = file.with_extension("new");
    let result = fs::write(&new, bytes).and_then(|()| fs::rename(&new, file));
    if result.is_err() {
        // The first error is the one to show.
        let _ = fs::remove_file(&new);
    }
    result.with_context(|| format!("{} couldn't be written", file.display()))
}

fn make_shortcut(shortcut: &Path, app: &Path) -> Result<()> {
    // SAFETY: COM is ready on this thread, and the strings outlive the calls that read them.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(app))?;
        link.SetDescription(&HSTRING::from("Git with a tree you can touch"))?;
        link.cast::<IPersistFile>()?
            .Save(&HSTRING::from(shortcut), true)
            .with_context(|| format!("{} couldn't be made", shortcut.display()))
    }
}
