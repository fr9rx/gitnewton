//! gitnewton's window: the branch tree of a repo, and everything around it.

pub mod bench;
mod dialogs;
pub mod field;
pub mod grow;
mod intro;
pub mod motion;
pub mod newton;
mod panels;
mod parts;
mod prose;
pub mod pulls;
mod show;
pub mod sound;
pub mod tree_view;
pub mod workspace;

use std::borrow::Cow;

use gpui::{App, Rgba, rgb};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

pub const SANS: &str = "Fira Sans";
pub const MONO: &str = "Fira Mono";

/// The mockup's colours.
pub fn background() -> Rgba {
    rgb(0x191b1f)
}
pub fn solid() -> Rgba {
    rgb(0x22252b)
}
pub fn ink() -> Rgba {
    rgb(0xf3f4f1)
}
pub fn soft() -> Rgba {
    rgb(0xb9bec6)
}
pub fn added() -> Rgba {
    rgb(0x5fd46c)
}
pub fn removed() -> Rgba {
    rgb(0xff8b7d)
}

/// Prepares fonts, glass and the reduced-motion setting. Call before opening a window.
pub fn init(cx: &mut App) -> anyhow::Result<()> {
    gitnewton_glass::install();
    cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../../../assets/fonts/FiraSans-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/FiraSans-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/FiraSans-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/FiraMono-Regular.ttf")),
    ])?;
    cx.set_reduce_motion(!animations_enabled());
    field::bind_keys(cx);
    Ok(())
}

/// Windows' "Show animations in Windows" setting.
fn animations_enabled() -> bool {
    let mut enabled = windows::core::BOOL(1);
    // SAFETY: this query writes one BOOL. If it fails, `enabled` stays true.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok();
    }
    enabled.as_bool()
}
