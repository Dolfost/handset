//! `handset menu`: the streams and their options in a dmenu-style launcher.

use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::client::Client;
use crate::config::{self, Facing, MIC_SOURCES, Orientation, number};
use crate::proto::{Action, CameraInfo, Kind, Phase, Request, Status};
use crate::run;

/// Launchers that read choices on stdin and print the chosen one, with the
/// option that takes the prompt.
const LAUNCHERS: [(&str, &[&str], &str); 7] = [
    ("walker", &["--dmenu"], "--placeholder"),
    ("fuzzel", &["--dmenu"], "--placeholder"),
    ("rofi", &["-dmenu", "-i"], "-p"),
    ("wofi", &["--dmenu"], "--prompt"),
    ("tofi", &[], "--prompt-text"),
    ("bemenu", &[], "-p"),
    ("dmenu", &[], "-p"),
];

struct Launcher {
    command: Vec<String>,
    prompt_flag: Option<String>,
}

impl Launcher {
    fn find(menu: &config::Menu) -> Result<Self> {
        if let Some(program) = menu.command.first() {
            let name = program.rsplit('/').next().unwrap_or(program);
            let known = LAUNCHERS.iter().find(|(launcher, ..)| *launcher == name).map(|(_, _, flag)| flag.to_string());
            return Ok(Self { command: menu.command.clone(), prompt_flag: menu.prompt_flag.clone().or(known) });
        }
        for (program, args, flag) in LAUNCHERS {
            if run::installed(program) {
                let command = std::iter::once(program).chain(args.iter().copied()).map(String::from).collect();
                return Ok(Self { command, prompt_flag: Some(flag.into()) });
            }
        }
        bail!(
            "no launcher found (walker, fuzzel, rofi, wofi, tofi, bemenu, dmenu); set [menu] command in the config file"
        )
    }

    /// Shows the choices; `None` when the menu was dismissed.
    fn pick(&self, prompt: &str, choices: &[String]) -> Result<Option<String>> {
        let mut command = Command::new(&self.command[0]);
        command.args(&self.command[1..]);
        if let Some(flag) = &self.prompt_flag {
            command.args([flag.as_str(), prompt]);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .with_context(|| format!("cannot run {}", self.command[0]))?;
        if let Some(mut stdin) = child.stdin.take() {
            // A launcher that exits early is a dismissed menu, not an error.
            let _ = stdin.write_all(choices.join("\n").as_bytes());
        }
        let out = child.wait_with_output()?;
        let choice = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok((out.status.success() && !choice.is_empty()).then_some(choice))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Entry {
    Stream(Kind),
    Lens,
    Size,
    Fps,
    Orientation,
    Mirror,
    Zoom,
    Torch,
    MicSource,
    Screen,
    Reset,
}

fn stream_label(kind: Kind, status: &Status) -> String {
    let stream = status.stream(kind);
    let name = match kind {
        Kind::Camera => "Camera",
        Kind::Mic => "Microphone",
    };
    let detail = stream.detail.as_deref().map(|detail| format!(" ({detail})")).unwrap_or_default();
    match stream.phase {
        Phase::Off => format!("{name}: off - turn on"),
        Phase::Failed => format!("{name}: failed{detail} - try again"),
        Phase::Live => format!("{name}: live{detail} - turn off"),
        Phase::Blocked => format!("{name}: blocked{detail} - turn off"),
        Phase::Connecting | Phase::Retrying => format!("{name}: {}{detail} - cancel", stream.phase.as_str()),
    }
}

fn zoom_label(value: &str) -> String {
    if value == "auto" { "auto".into() } else { format!("{value}x") }
}

fn entries(status: &Status, cameras: &[CameraInfo]) -> Vec<(String, Entry)> {
    let setting = |key| status.setting(key);
    let lens = match setting("camera.id") {
        "auto" => format!("{}, picked by the phone", setting("camera.facing")),
        id => match cameras.iter().find(|camera| camera.id == id) {
            Some(camera) => format!("camera {id} ({})", camera.facing),
            None => format!("camera {id}"),
        },
    };
    let mut entries = vec![
        (stream_label(Kind::Camera, status), Entry::Stream(Kind::Camera)),
        (stream_label(Kind::Mic, status), Entry::Stream(Kind::Mic)),
        (format!("Lens: {lens}"), Entry::Lens),
        (format!("Resolution: {}", setting("camera.size")), Entry::Size),
        (format!("Frame rate: {}", setting("camera.fps")), Entry::Fps),
        (format!("Orientation: {}", setting("camera.orientation")), Entry::Orientation),
        (format!("Mirror: {}", setting("camera.mirror")), Entry::Mirror),
        (format!("Zoom: {}", zoom_label(setting("camera.zoom"))), Entry::Zoom),
        (format!("Torch: {}", setting("camera.torch")), Entry::Torch),
        (format!("Microphone source: {}", setting("mic.source")), Entry::MicSource),
        ("Screen: open in a window".into(), Entry::Screen),
    ];
    if !status.changed.is_empty() {
        entries.push(("Reset the options to the config file".into(), Entry::Reset));
    }
    entries
}

/// The camera the current options select.
fn current<'a>(status: &Status, cameras: &'a [CameraInfo]) -> Option<&'a CameraInfo> {
    match status.setting("camera.id") {
        "auto" => cameras.iter().find(|camera| camera.facing == status.setting("camera.facing")),
        id => cameras.iter().find(|camera| camera.id == id),
    }
}

fn area(size: &str) -> Option<i64> {
    let (width, height) = size.split_once('x')?;
    Some(width.parse::<i64>().ok()? * height.parse::<i64>().ok()?)
}

/// The zoom steps worth offering inside a camera's range.
fn zoom_steps(min: f32, max: f32) -> Vec<f32> {
    let mut steps: Vec<f32> =
        [1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 8.0, 10.0].into_iter().filter(|step| *step > min && *step < max).collect();
    steps.insert(0, min);
    if max > min {
        steps.push(max);
    }
    steps
}

/// The options to change so that `camera` gets a size, a frame rate and a
/// zoom it supports, each as close to the current one as it has.
fn fit(status: &Status, camera: &CameraInfo) -> Vec<(&'static str, String)> {
    let mut options = Vec::new();
    let size = status.setting("camera.size");
    if size != "auto" && !camera.sizes.is_empty() && !camera.sizes.iter().any(|supported| supported == size) {
        let wanted = area(size).unwrap_or(1920 * 1080);
        if let Some(nearest) =
            camera.sizes.iter().min_by_key(|size| area(size).map_or(i64::MAX, |area| (area - wanted).abs()))
        {
            options.push(("camera.size", nearest.clone()));
        }
    }
    if let Ok(fps) = status.setting("camera.fps").parse::<u32>()
        && !camera.fps.is_empty()
        && !camera.fps.contains(&fps)
        && let Some(nearest) =
            camera.fps.iter().filter(|supported| **supported <= fps).max().or(camera.fps.iter().min())
    {
        options.push(("camera.fps", nearest.to_string()));
    }
    if let Ok(zoom) = status.setting("camera.zoom").parse::<f32>() {
        let clamped = zoom.clamp(camera.zoom_min, camera.zoom_max.max(camera.zoom_min));
        if clamped != zoom {
            options.push(("camera.zoom", number(clamped)));
        }
    }
    options
}

/// A submenu of values. The current one is ticked; text typed instead of a
/// choice is taken as the value.
fn choose(launcher: &Launcher, prompt: &str, current: &str, values: &[(String, String)]) -> Result<Option<String>> {
    const TICK: &str = "  ✓";
    let labels: Vec<String> = values
        .iter()
        .map(|(label, value)| if value == current { format!("{label}{TICK}") } else { label.clone() })
        .collect();
    let Some(choice) = launcher.pick(prompt, &labels)? else { return Ok(None) };
    let choice = choice.strip_suffix(TICK).unwrap_or(&choice).trim();
    Ok(Some(
        values.iter().find(|(label, _)| label == choice).map_or_else(|| choice.to_string(), |(_, value)| value.clone()),
    ))
}

fn plain(values: impl IntoIterator<Item = impl ToString>) -> Vec<(String, String)> {
    values.into_iter().map(|value| (value.to_string(), value.to_string())).collect()
}

fn with_auto(mut values: Vec<(String, String)>, label: &str) -> Vec<(String, String)> {
    values.push((label.to_string(), "auto".to_string()));
    values
}

pub fn run(client: &mut Client) -> Result<()> {
    let launcher = Launcher::find(&config::load(None).map(|(config, _)| config.menu).unwrap_or_default())?;
    // The phone may be out of reach; the menu then offers general choices.
    let cameras = client.cameras(false).unwrap_or_default();

    loop {
        let status = client.status()?;
        let entries = entries(&status, &cameras);
        let labels: Vec<String> = entries.iter().map(|(label, _)| label.clone()).collect();
        let Some(choice) = launcher.pick("Phone", &labels)? else { return Ok(()) };
        let Some((_, entry)) = entries.iter().find(|(label, _)| *label == choice) else { return Ok(()) };
        let setting = |key| status.setting(key);
        let camera = current(&status, &cameras);

        let key = match entry {
            Entry::Stream(kind) => {
                client.request(&Request::Stream { stream: *kind, action: Action::Toggle })?;
                return Ok(());
            }
            Entry::Screen => {
                // Left running on its own; the menu is done.
                Command::new(std::env::current_exe()?).arg("screen").stdin(Stdio::null()).spawn()?;
                return Ok(());
            }
            Entry::Reset => {
                client.request(&Request::Reset { key: None })?;
                continue;
            }
            Entry::Mirror => {
                client.set(&[("camera.mirror", if setting("camera.mirror") == "on" { "off" } else { "on" })])?;
                continue;
            }
            Entry::Torch => {
                client.set(&[("camera.torch", if setting("camera.torch") == "on" { "off" } else { "on" })])?;
                continue;
            }
            Entry::Lens => {
                let mut values: Vec<(String, String)> = Facing::ALL
                    .iter()
                    .take(2)
                    .map(|facing| (format!("{}, picked by the phone", facing.as_str()), facing.as_str().into()))
                    .collect();
                for camera in &cameras {
                    let zoom = if camera.zoom_max > camera.zoom_min {
                        format!(", zoom {}-{}x", number(camera.zoom_min), number(camera.zoom_max))
                    } else {
                        String::new()
                    };
                    values.push((
                        format!("camera {}: {}, {}{zoom}", camera.id, camera.facing, camera.sensor),
                        camera.id.clone(),
                    ));
                }
                let now = match setting("camera.id") {
                    "auto" => setting("camera.facing"),
                    id => id,
                };
                let Some(value) = choose(&launcher, "Lens", now, &values)? else { continue };
                let picked = cameras.iter().find(|camera| camera.id == value);
                let mut options: Vec<(&str, String)> = match picked {
                    Some(camera) => vec![("camera.id", camera.id.clone()), ("camera.facing", camera.facing.clone())],
                    None if Facing::ALL.iter().any(|facing| facing.as_str() == value) => {
                        vec![("camera.id", "auto".into()), ("camera.facing", value.clone())]
                    }
                    None => vec![("camera.id", value.clone())],
                };
                let target = picked.or_else(|| cameras.iter().find(|camera| camera.facing == value));
                if let Some(target) = target {
                    options.extend(fit(&status, target));
                }
                let options: Vec<(&str, &str)> = options.iter().map(|(key, value)| (*key, value.as_str())).collect();
                report(client.set(&options));
                continue;
            }
            Entry::Size => {
                let sizes = match camera {
                    Some(camera) if !camera.sizes.is_empty() => camera.sizes.clone(),
                    _ => ["3840x2160", "2560x1440", "1920x1080", "1280x720", "640x480"].map(String::from).to_vec(),
                };
                ("camera.size", "Resolution", with_auto(plain(sizes), "auto (the largest)"))
            }
            Entry::Fps => {
                let rates = match camera {
                    Some(camera) if !camera.fps.is_empty() => camera.fps.clone(),
                    _ => vec![15, 24, 30, 60],
                };
                ("camera.fps", "Frame rate", with_auto(plain(rates), "auto"))
            }
            Entry::Orientation => (
                "camera.orientation",
                "Orientation",
                plain(Orientation::ALL.iter().map(|orientation| orientation.as_str())),
            ),
            Entry::Zoom => {
                let (min, max) = camera.map_or((1.0, 5.0), |camera| (camera.zoom_min, camera.zoom_max));
                let steps =
                    zoom_steps(min, max).into_iter().map(|step| (format!("{}x", number(step)), number(step))).collect();
                ("camera.zoom", "Zoom", with_auto(steps, "auto"))
            }
            Entry::MicSource => ("mic.source", "Microphone source", plain(MIC_SOURCES)),
        };
        let (key, prompt, values) = key;
        if let Some(value) = choose(&launcher, prompt, setting(key), &values)? {
            report(client.set(&[(key, &value)]));
        }
    }
}

/// A refused value is shown and the menu goes on.
fn report(result: Result<()>) {
    if let Err(error) = result {
        eprintln!("handset: {error:#}");
        if run::installed("notify-send") {
            let _ = Command::new("notify-send").args(["--app-name=handset", "handset", &format!("{error:#}")]).status();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> CameraInfo {
        CameraInfo {
            id: "1".into(),
            facing: "front".into(),
            sensor: "2592x1944".into(),
            fps: vec![10, 15, 24],
            zoom_min: 1.0,
            zoom_max: 4.0,
            sizes: vec!["2592x1944".into(), "1920x1080".into(), "1280x720".into()],
        }
    }

    fn status(options: &[(&str, &str)]) -> Status {
        let mut config = config::Config::default();
        for (key, value) in options {
            config.set(key, value).unwrap();
        }
        Status { settings: config.settings(), ..Status::default() }
    }

    #[test]
    fn zoom_steps_stay_in_range() {
        assert_eq!(zoom_steps(0.6, 10.0), [0.6, 1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 8.0, 10.0]);
        assert_eq!(zoom_steps(1.0, 4.0), [1.0, 1.5, 2.0, 3.0, 4.0]);
        assert_eq!(zoom_steps(1.0, 1.0), [1.0]);
    }

    #[test]
    fn fit_leaves_supported_options_alone() {
        assert!(fit(&status(&[("camera.fps", "24")]), &camera()).is_empty());
    }

    #[test]
    fn fit_moves_to_the_nearest_supported() {
        let options =
            fit(&status(&[("camera.size", "2560x1440"), ("camera.fps", "30"), ("camera.zoom", "8")]), &camera());
        assert_eq!(
            options,
            [
                ("camera.size", "2592x1944".to_string()),
                ("camera.fps", "24".to_string()),
                ("camera.zoom", "4".to_string())
            ]
        );
    }

    #[test]
    fn labels_tell_what_a_choice_does() {
        let mut status = status(&[]);
        assert_eq!(stream_label(Kind::Camera, &status), "Camera: off - turn on");
        status.mic.phase = Phase::Failed;
        status.mic.detail = Some("no phone".into());
        assert_eq!(stream_label(Kind::Mic, &status), "Microphone: failed (no phone) - try again");
        assert_eq!(entries(&status, &[]).len(), 11);
    }
}
