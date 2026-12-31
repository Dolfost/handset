//! The scrcpy command lines, and reading its list of cameras.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Result, bail};

use crate::config::{Camera, Mic, number};
use crate::proto::CameraInfo;
use crate::run;

pub fn program() -> String {
    std::env::var("HANDSET_SCRCPY").ok().filter(|path| !path.is_empty()).unwrap_or_else(|| "scrcpy".into())
}

/// The arguments that stream the camera into a v4l2loopback device.
pub fn camera_args(serial: &str, camera: &Camera, sink: &Path) -> Vec<String> {
    let mut args = vec![format!("--serial={serial}"), "--video-source=camera".into()];
    match &camera.id {
        Some(id) => args.push(format!("--camera-id={id}")),
        None => args.push(format!("--camera-facing={}", camera.facing.as_str())),
    }
    if let Some(size) = &camera.size {
        args.push(format!("--camera-size={size}"));
    }
    if let Some(fps) = camera.fps {
        args.push(format!("--camera-fps={fps}"));
    }
    if let Some(zoom) = camera.zoom {
        args.push(format!("--camera-zoom={}", number(zoom)));
    }
    if camera.torch {
        args.push("--camera-torch".into());
    }
    args.push(format!("--video-codec={}", camera.codec));
    if let Some(rate) = &camera.bit_rate {
        args.push(format!("--video-bit-rate={rate}"));
    }
    let flip = if camera.mirror { "flip" } else { "" };
    args.push(format!("--capture-orientation={flip}{}", camera.orientation.degrees()));
    args.extend(["--no-audio".into(), "--no-window".into(), format!("--v4l2-sink={}", sink.display())]);
    args.extend(camera.extra_args.iter().cloned());
    args
}

/// The arguments that play the phone's microphone; where the sound goes is
/// decided by the environment (`audio::route`).
pub fn mic_args(serial: &str, mic: &Mic) -> Vec<String> {
    let mut args = vec![
        format!("--serial={serial}"),
        "--no-video".into(),
        "--no-window".into(),
        format!("--audio-source={}", mic.source),
        format!("--audio-codec={}", mic.codec),
        format!("--audio-buffer={}", mic.buffer),
        // Without it scrcpy carries on with no sound when capture fails.
        "--require-audio".into(),
    ];
    if let Some(rate) = &mic.bit_rate {
        args.push(format!("--audio-bit-rate={rate}"));
    }
    args.extend(mic.extra_args.iter().cloned());
    args
}

/// Asks the phone for its cameras and the sizes each one captures at.
pub fn cameras(serial: &str) -> Result<Vec<CameraInfo>> {
    let out = run::capture(
        Command::new(program()).arg(format!("--serial={serial}")).arg("--list-camera-sizes"),
        Duration::from_secs(20),
    )?;
    let cameras = parse_cameras(&out.text);
    if cameras.is_empty() {
        let reason = out.text.lines().rev().find(|line| line.contains("ERROR")).unwrap_or("it listed none");
        bail!("scrcpy could not list the cameras: {}", reason.trim());
    }
    Ok(cameras)
}

/// Reads the output of `scrcpy --list-camera-sizes`:
///
/// ```text
///     --camera-id=3    (back, 4096x3072, fps={10, 15, 30}, zoom-range=[0,6, 10])
///         - 4096x3072
///         - 1920x1080
/// ```
///
/// The phone formats the numbers, so a zoom of 0.6 can arrive as `0,6`.
pub fn parse_cameras(text: &str) -> Vec<CameraInfo> {
    let mut cameras: Vec<CameraInfo> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("--camera-id=") {
            let (id, about) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let about = about.trim().trim_start_matches('(').trim_end_matches(')');
            let mut camera = CameraInfo { id: id.to_string(), zoom_min: 1.0, zoom_max: 1.0, ..CameraInfo::default() };
            let mut plain = about.split(", ").take_while(|part| !part.contains('='));
            camera.facing = plain.next().unwrap_or_default().to_string();
            camera.sensor = plain.next().unwrap_or_default().to_string();
            if let Some(list) = between(about, "fps={", "}") {
                camera.fps = list.split(',').filter_map(|fps| fps.trim().parse().ok()).collect();
            }
            if let Some((min, max)) = between(about, "zoom-range=[", "]").and_then(|range| range.split_once(", ")) {
                let read = |text: &str| text.trim().replace(',', ".").parse::<f32>().ok();
                if let (Some(min), Some(max)) = (read(min), read(max)) {
                    (camera.zoom_min, camera.zoom_max) = (min, max);
                }
            }
            cameras.push(camera);
        } else if let Some(size) = line.strip_prefix("- ") {
            // High-speed sizes come as "1280x720 (fps=[120, 240])"; only the plain ones are offered.
            if let (Some(camera), false) = (cameras.last_mut(), size.contains(' ')) {
                camera.sizes.push(size.to_string());
            }
        }
    }
    cameras
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let rest = &text[text.find(open)? + open.len()..];
    Some(&rest[..rest.find(close)?])
}

/// The last thing scrcpy complained about, as a one-line reason.
pub fn complaint(line: &str) -> Option<String> {
    let line = line.trim();
    let text = line.strip_prefix("[server] ").unwrap_or(line);
    let text = text.strip_prefix("ERROR: ").or_else(|| text.strip_prefix("WARN: "))?;
    Some(text.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Facing, Orientation};

    const LISTING: &str = "\
[server] INFO: Device: [Xiaomi] Xiaomi 2412DPC0AG (Android 17)
[server] INFO: List of cameras:
    --camera-id=0    (back, 4096x3072, fps={14, 20, 24, 30}, zoom-range=[1, 10])
        - 4096x3072
        - 1920x1080
    --camera-id=1    (front, 2592x1944, fps={10, 15, 20, 24, 30}, zoom-range=[1, 10])
        - 2592x1944
        - 1280x720
      High speed capture (--camera-high-speed):
        - 1280x720 (fps=[120, 240])
    --camera-id=3    (back, 4096x3072, fps={10, 15, 20, 24, 30}, zoom-range=[0,6, 10])
        - 1920x1080
    --camera-id=7    (external, 640x480, fps={30})
";

    #[test]
    fn parses_the_camera_list() {
        let cameras = parse_cameras(LISTING);
        assert_eq!(cameras.len(), 4);
        assert_eq!(cameras[0].id, "0");
        assert_eq!(cameras[0].facing, "back");
        assert_eq!(cameras[0].sensor, "4096x3072");
        assert_eq!(cameras[0].fps, [14, 20, 24, 30]);
        assert_eq!((cameras[0].zoom_min, cameras[0].zoom_max), (1.0, 10.0));
        assert_eq!(cameras[0].sizes, ["4096x3072", "1920x1080"]);
        assert_eq!(cameras[1].sizes, ["2592x1944", "1280x720"]);
        assert_eq!((cameras[2].zoom_min, cameras[2].zoom_max), (0.6, 10.0));
        assert_eq!(cameras[3].facing, "external");
        assert_eq!((cameras[3].zoom_min, cameras[3].zoom_max), (1.0, 1.0));
    }

    #[test]
    fn camera_arguments() {
        let mut camera = Camera::default();
        let args = camera_args("phone:5555", &camera, Path::new("/dev/video11"));
        assert_eq!(
            args,
            [
                "--serial=phone:5555",
                "--video-source=camera",
                "--camera-facing=back",
                "--camera-size=1920x1080",
                "--camera-fps=30",
                "--video-codec=h264",
                "--video-bit-rate=16M",
                "--capture-orientation=0",
                "--no-audio",
                "--no-window",
                "--v4l2-sink=/dev/video11",
            ]
        );

        camera.id = Some("3".into());
        camera.facing = Facing::Front;
        camera.orientation = Orientation::Portrait;
        camera.mirror = true;
        camera.zoom = Some(0.6);
        camera.torch = true;
        camera.size = None;
        let args = camera_args("phone:5555", &camera, Path::new("/dev/video11"));
        assert!(args.contains(&"--camera-id=3".to_string()));
        assert!(args.contains(&"--camera-zoom=0.6".to_string()));
        assert!(args.contains(&"--camera-torch".to_string()));
        assert!(args.contains(&"--capture-orientation=flip90".to_string()));
        assert!(!args.iter().any(|arg| arg.starts_with("--camera-facing") || arg.starts_with("--camera-size")));
    }

    #[test]
    fn mic_arguments() {
        let args = mic_args("phone:5555", &Mic::default());
        assert!(args.contains(&"--audio-source=mic".to_string()));
        assert!(args.contains(&"--no-video".to_string()));
        assert!(args.contains(&"--require-audio".to_string()));
    }

    #[test]
    fn complaints() {
        assert_eq!(complaint("[server] WARN: Camera disconnected").as_deref(), Some("Camera disconnected"));
        assert_eq!(complaint("ERROR: Could not open v4l2 sink").as_deref(), Some("Could not open v4l2 sink"));
        assert_eq!(complaint("[server] INFO: Using camera '0'"), None);
    }
}
