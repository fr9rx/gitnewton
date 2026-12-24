#![windows_subsystem = "windows"]

use std::{path::PathBuf, time::Duration};

use anyhow::{Context as _, Result, bail};
use gitnewton::{
    bench::{Bench, Scene},
    glass_test::{GlassTest, Options},
};
use gitnewton_core::sample;
use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};

const HELP: &str = "The glass test takes:
  --commits <count>   show a generated history instead of the sample project
  --bench <scene>     glide, hover, zoom, diff or idle: measure frames, then quit
  --seconds <count>   how long to measure (10)
  --report <file>     where to write the measurements (bench.txt)
  --maximized         fill the screen";

struct Arguments {
    options: Options,
    maximized: bool,
    /// Count the frames drawn while nothing happens, and write the number here.
    idle_report: Option<PathBuf>,
}

fn arguments() -> Result<Arguments> {
    let mut commits = None;
    let mut scene = None;
    let mut seconds = 10.0;
    let mut report = PathBuf::from("bench.txt");
    let mut maximized = false;
    let mut idle = false;
    let mut rest = std::env::args().skip(1);
    while let Some(name) = rest.next() {
        if name == "--maximized" {
            maximized = true;
            continue;
        }
        let value = rest
            .next()
            .with_context(|| format!("{name} needs a value\n{HELP}"))?;
        match name.as_str() {
            "--commits" => commits = Some(value.parse().context("--commits needs a number")?),
            "--bench" if value == "idle" => idle = true,
            "--bench" => scene = Some(Scene::parse(&value).context("unknown bench scene")?),
            "--seconds" => seconds = value.parse().context("--seconds needs a number")?,
            "--report" => report = value.into(),
            _ => bail!("unknown argument {name}\n{HELP}"),
        }
    }
    Ok(Arguments {
        idle_report: idle.then(|| report.clone()),
        options: Options {
            tree: commits.map_or_else(sample::mockup, sample::generated),
            diff_lines: 10_000,
            wide_diff: scene == Some(Scene::Diff),
            bench: scene.map(|scene| Bench::new(scene, seconds, report)),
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
                window_min_size: Some(size(px(720.0), px(480.0))),
                ..Default::default()
            },
            |_, cx| {
                let calm = cx.reduce_motion();
                cx.new(|_| GlassTest::new(options, calm))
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
