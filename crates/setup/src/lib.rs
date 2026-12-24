//! What the installer and the uninstaller share: where things go, and the question box.

use std::path::PathBuf;

use anyhow::Result;
use windows::{
    Win32::{
        System::{Com::CoTaskMemFree, LibraryLoader::GetModuleHandleW},
        UI::{
            Controls::{
                TASKDIALOG_BUTTON, TASKDIALOGCONFIG, TASKDIALOGCONFIG_0,
                TDF_ALLOW_DIALOG_CANCELLATION, TDF_VERIFICATION_FLAG_CHECKED, TaskDialogIndirect,
            },
            Shell::{
                FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_UserProgramFiles, KF_FLAG_CREATE,
                SHGetKnownFolderPath,
            },
        },
    },
    core::{BOOL, GUID, HSTRING, PCWSTR},
};

pub const APP: &str = "gitnewton.exe";
pub const UNINSTALL: &str = "uninstall.exe";
/// Where Windows looks for the apps it lists in Settings, under the current user.
pub const UNINSTALL_KEYS: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
pub const KEY_NAME: &str = "gitnewton";

pub struct Places {
    pub folder: PathBuf,
    pub start_menu: PathBuf,
    pub desktop: PathBuf,
}

impl Places {
    pub fn find() -> Result<Self> {
        Ok(Self {
            folder: known_folder(&FOLDERID_UserProgramFiles)?.join("gitnewton"),
            start_menu: known_folder(&FOLDERID_Programs)?.join("gitnewton.lnk"),
            desktop: known_folder(&FOLDERID_Desktop)?.join("gitnewton.lnk"),
        })
    }
}

fn known_folder(id: &GUID) -> Result<PathBuf> {
    // SAFETY: Windows returns a string that ends in zero, which is copied and then freed once.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_CREATE, None)?;
        let folder = path.to_hstring().to_os_string();
        CoTaskMemFree(Some(path.0.cast()));
        Ok(folder.into())
    }
}

pub fn is_quiet() -> bool {
    std::env::args_os().any(|argument| argument == "--quiet")
}

pub struct Answer {
    pub is_yes: bool,
    pub is_checked: bool,
}

/// Shows a box with a `yes` button (if any), a `no` button and a ticked checkbox (if any).
pub fn ask(
    title: &str,
    text: &str,
    yes: Option<&str>,
    no: &str,
    checkbox: Option<&str>,
) -> Result<Answer> {
    const YES: i32 = 100;
    /// The button number Windows also gives for Esc and the close button.
    const NO: i32 = 2;
    let (title, text, no) = (HSTRING::from(title), HSTRING::from(text), HSTRING::from(no));
    let yes = yes.map(HSTRING::from);
    let checkbox = checkbox.map(HSTRING::from);
    let window_title = HSTRING::from("gitnewton");
    let mut buttons = Vec::new();
    if let Some(yes) = &yes {
        buttons.push(TASKDIALOG_BUTTON {
            nButtonID: YES,
            pszButtonText: PCWSTR(yes.as_ptr()),
        });
    }
    buttons.push(TASKDIALOG_BUTTON {
        nButtonID: NO,
        pszButtonText: PCWSTR(no.as_ptr()),
    });
    let mut pressed = 0;
    let mut checked = BOOL(0);
    // SAFETY: every string and the button list live until the box has closed.
    unsafe {
        let config = TASKDIALOGCONFIG {
            cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
            hInstance: GetModuleHandleW(None)?.into(),
            dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_VERIFICATION_FLAG_CHECKED,
            pszWindowTitle: PCWSTR(window_title.as_ptr()),
            // Icon number 1 in the exe file.
            Anonymous1: TASKDIALOGCONFIG_0 {
                pszMainIcon: PCWSTR(std::ptr::without_provenance(1)),
            },
            pszMainInstruction: PCWSTR(title.as_ptr()),
            pszContent: PCWSTR(text.as_ptr()),
            cButtons: buttons.len() as u32,
            pButtons: buttons.as_ptr(),
            pszVerificationText: checkbox
                .as_ref()
                .map_or(PCWSTR::null(), |text| PCWSTR(text.as_ptr())),
            ..Default::default()
        };
        TaskDialogIndirect(&config, Some(&mut pressed), None, Some(&mut checked))?;
    }
    Ok(Answer {
        is_yes: pressed == YES,
        is_checked: checked.as_bool(),
    })
}

/// Runs the program's work, and shows what went wrong unless it must stay quiet.
pub fn report(result: Result<()>, title: &str) -> Result<()> {
    if let Err(error) = &result
        && !is_quiet()
    {
        ask(title, &format!("{error:#}"), None, "Close", None)?;
    }
    result
}
