//! The soft click when the cradle hits, and the choice to have it.
//!
//! The sound is worked out here, so there is no file to ship and no library to add.

use std::{
    f32::consts::TAU,
    fs, io,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use windows::{
    Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT},
    core::PCWSTR,
};

const RATE: u32 = 44_100;
const SECONDS: f32 = 0.07;
/// The hardest hit, as a part of the loudest sound there is.
const VOLUME: f32 = 0.16;
/// Hits are played at the nearest of these.
const LEVELS: [f32; 4] = [1.0, 0.5, 0.25, 0.12];

/// They stay in memory for good, because Windows reads them while they play.
static CLICKS: LazyLock<[Vec<u8>; 4]> = LazyLock::new(|| LEVELS.map(click));

/// Two steel balls that touch: a few high tones that are gone at once. A WAV file.
fn click(loud: f32) -> Vec<u8> {
    let count = (RATE as f32 * SECONDS) as u32;
    let bytes = count * 2;
    let mut file = Vec::with_capacity(44 + bytes as usize);
    file.extend(b"RIFF");
    file.extend((36 + bytes).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    file.extend(1u16.to_le_bytes()); // plain samples
    file.extend(1u16.to_le_bytes()); // one channel
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 2).to_le_bytes());
    file.extend(2u16.to_le_bytes());
    file.extend(16u16.to_le_bytes());
    file.extend(b"data");
    file.extend(bytes.to_le_bytes());
    for index in 0..count {
        let time = index as f32 / RATE as f32;
        let tone = |pitch: f32, share: f32, fade: f32| {
            share * (time * pitch * TAU).sin() * (-time / fade).exp()
        };
        let sum = tone(1_900.0, 0.5, 0.012) + tone(3_350.0, 0.3, 0.008) + tone(5_200.0, 0.2, 0.004);
        // Half a millisecond to start and a fade at the end, so nothing crackles.
        let edge = (time / 0.0005)
            .min((SECONDS - time) / 0.005)
            .clamp(0.0, 1.0);
        let sample = sum * edge * loud * VOLUME * i16::MAX as f32;
        file.extend((sample as i16).to_le_bytes());
    }
    file
}

/// Plays a click. Opening the sound device can take a moment, so not on the UI thread.
pub fn play(loud: f32) {
    let away = |level: f32| (level - loud).abs();
    let nearest = (0..LEVELS.len()).min_by(|&a, &b| away(LEVELS[a]).total_cmp(&away(LEVELS[b])));
    let sound = &CLICKS[nearest.unwrap_or(0)];
    // SAFETY: with SND_MEMORY this points to a whole WAV file, which is never freed.
    // Without a sound device it fails, and silence is fine.
    unsafe {
        let _ = PlaySoundW(
            PCWSTR(sound.as_ptr().cast()),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

/// Where the choice is kept: beside the list of recent repos.
pub fn file_beside(recent: &Path) -> PathBuf {
    recent.with_file_name("sound.txt")
}

/// On, unless it was turned off.
pub fn is_on(file: &Path) -> bool {
    fs::read_to_string(file).map_or(true, |text| text.trim() != "off")
}

pub fn remember(file: &Path, on: bool) -> io::Result<()> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(file, if on { "on\n" } else { "off\n" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_is_a_whole_quiet_wav_file() {
        for (sound, loud) in CLICKS.iter().zip(LEVELS) {
            let size = u32::from_le_bytes(sound[4..8].try_into().unwrap());
            assert_eq!(size as usize + 8, sound.len());
            let samples = sound[44..].chunks(2);
            let samples = samples.map(|two| i16::from_le_bytes([two[0], two[1]]));
            let highest = samples.map(i16::unsigned_abs).max().unwrap() as f32;
            let highest = highest / i16::MAX as f32;
            assert!(highest > 0.0 && highest <= VOLUME * loud, "{highest}");
        }
    }

    #[test]
    fn the_choice_is_remembered() {
        let folder = std::env::temp_dir().join(format!("gitnewton-sound-{}", std::process::id()));
        let file = file_beside(&folder.join("recent.txt"));
        assert!(is_on(&file), "on by default");
        remember(&file, false).unwrap();
        assert!(!is_on(&file));
        remember(&file, true).unwrap();
        assert!(is_on(&file));
        fs::remove_dir_all(&folder).unwrap();
    }
}
