#![windows_subsystem = "windows"]

use std::{path::PathBuf, time::Duration};

use anyhow::{Context as _, Result, bail};
use gitnewton::{
    bench::{Bench, Scene},
    sound,
    workspace::{Options, Source, Workspace},
};
use gitnewton_core::{recent, sample};
use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};

const HELP: &str = "gitnewton [folder]
  Opens the repo in a folder, or the last one that was open.

For tests and measurements:
  --sample            show the sample project instead of a repo
  --commits <count>   show a generated history instead of a repo
  --bench <scene>     glide, hover, zoom, diff, newton, intro or idle: measure frames, then quit
  --seconds <count>   how long to measure (10)
  --report <file>     where to write the measurements (bench.txt)
  --recent <file>     where the list of recent repos is kept
  --maximized         fill the screen";

struct Arguments {
    options: Options,
    maximized: bool,
    /// Count the frames drawn while nothing happens, and write the number here.
    idle_report: Option<PathBuf>,
}

fn arguments() -> Result<Arguments> {
    let mut folder = None;
    let mut is_sample = false;
    let mut commits = None;
    let mut scene = None;
    let mut seconds = 10.0;
    let mut report = PathBuf::from("bench.txt");
    let mut recent_file = recent::default_file();
    let mut maximized = false;
    let mut idle = false;
    let mut rest = std::env::args_os().skip(1);
    while let Some(argument) = rest.next() {
        let Some(name) = argument.to_str().filter(|text| text.starts_with("--")) else {
            folder = Some(PathBuf::from(argument));
            continue;
        };
        match name {
            "--maximized" => {
                maximized = true;
                continue;
            }
            "--sample" => {
                is_sample = true;
                continue;
            }
            _ => {}
        }
        let value = rest
            .next()
            .with_context(|| format!("{name} needs a value\n{HELP}"))?;
        let text = value.to_string_lossy();
        match name {
            "--commits" => commits = Some(text.parse().context("--commits needs a number")?),
            "--bench" if text == "idle" => idle = true,
            "--bench" => scene = Some(Scene::parse(&text).context("unknown bench scene")?),
            "--seconds" => seconds = text.parse().context("--seconds needs a number")?,
            "--report" => report = value.into(),
            "--recent" => recent_file = Some(value.into()),
            _ => bail!("unknown argument {name}\n{HELP}"),
        }
    }
    // A measurement without a folder uses made-up data, so it can be repeated.
    let is_sample = is_sample || commits.is_some() || (scene.is_some() && folder.is_none());
    let source = if is_sample {
        Source::Sample {
            tree: commits.map_or_else(sample::mockup, sample::generated),
            diff_lines: 10_000,
        }
    } else {
        let last = || recent::load(recent_file.as_ref()?).into_iter().next();
        Source::Folder(folder.or_else(last))
    };
    Ok(Arguments {
        idle_report: idle.then(|| report.clone()),
        options: Options {
            source,
            intro: scene == Some(Scene::Intro) || !(is_sample || idle || scene.is_some()),
            sound_file: recent_file
                .as_deref()
                .filter(|_| scene.is_none())
                .map(sound::file_beside),
            bench: scene.map(|scene| Bench::new(scene, seconds, report)),
            recent_file,
        },
        maximized,
    })
}

fn main() -> Result<()> {
    let Arguments {
        options,
        maximized,
        idle_report,
    } = arguments()?;
    gpui_platform::application().run(move |cx: &mut App| {
        gitnewton::init(cx).expect("the fonts are part of the program");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let bounds = Bounds::centered(None, size(px(1400.0), px(860.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(if maximized {
                    WindowBounds::Maximized(bounds)
                } else {
                    WindowBounds::Windowed(bounds)
                }),
                titlebar: Some(TitlebarOptions {
                    title: Some("gitnewton".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(860.0), px(520.0))),
                ..Default::default()
            },
            |_, cx| {
                let calm = cx.reduce_motion();
                cx.new(|_| Workspace::new(options, calm))
            },
        )
        .detach_and_log_err(cx);
        if let Some(report) = idle_report {
            cx.spawn(async move |cx| {
                let timer = |seconds| cx.background_executor().timer(Duration::from_secs(seconds));
                timer(10).await;
                let before = gitnewton_glass::stats().frames;
                timer(10).await;
                let drawn = gitnewton_glass::stats().frames - before;
                let text = format!("frames drawn in 10 idle seconds: {drawn}\n");
                std::fs::write(&report, text).expect("the report file can be written");
                cx.update(|cx| cx.quit());
            })
            .detach();
        }
    });
    Ok(())
}
