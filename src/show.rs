//! What the terminal and the status bar are told.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;

use crate::proto::{CameraInfo, Kind, Phase, Status};

fn ago(since: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |now| now.as_secs());
    let secs = now.saturating_sub(since);
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        _ => format!("{}h {:02}m", secs / 3600, secs % 3600 / 60),
    }
}

fn camera_options(status: &Status) -> String {
    let setting = |key| status.setting(key);
    let lens = match setting("camera.id") {
        "auto" => setting("camera.facing").to_string(),
        id => format!("camera {id}"),
    };
    let mut text = format!("{lens}, {}", setting("camera.size"));
    match setting("camera.fps") {
        "auto" => {}
        fps => text.push_str(&format!("@{fps}")),
    }
    text.push_str(&format!(", {}", setting("camera.orientation")));
    if setting("camera.mirror") == "on" {
        text.push_str(", mirrored");
    }
    match setting("camera.zoom") {
        "auto" => {}
        zoom => text.push_str(&format!(", zoom {zoom}x")),
    }
    if setting("camera.torch") == "on" {
        text.push_str(", torch on");
    }
    text
}

fn options(kind: Kind, status: &Status) -> String {
    match kind {
        Kind::Camera => camera_options(status),
        Kind::Mic => status.setting("mic.source").to_string(),
    }
}

/// One line about a stream: its phase, for how long, and why.
fn stream_line(kind: Kind, status: &Status) -> String {
    let stream = status.stream(kind);
    let mut line = stream.phase.as_str().to_string();
    if stream.phase != Phase::Off {
        line.push_str(&format!(" for {}", ago(stream.since)));
    }
    if let Some(detail) = &stream.detail {
        line.push_str(&format!(": {detail}"));
    }
    if stream.restarts > 0 && stream.phase.running() {
        match stream.restarts {
            1 => line.push_str(" (restarted once)"),
            times => line.push_str(&format!(" (restarted {times} times)")),
        }
    }
    line
}

/// `handset status`.
pub fn status(status: &Status) -> String {
    let mut out = format!("device  {}\n", status.device);
    for kind in [Kind::Camera, Kind::Mic] {
        out.push_str(&format!("{:<7} {}\n", kind.as_str(), stream_line(kind, status)));
        out.push_str(&format!("        {}\n", options(kind, status)));
    }
    if let Some(device) = &status.video_device {
        out.push_str(&format!("video   {device}\n"));
    }
    if !status.changed.is_empty() {
        out.push_str(&format!("changed {}\n", status.changed.join(", ")));
    }
    out
}

/// `handset cameras`.
pub fn cameras(cameras: &[CameraInfo], sizes: bool) -> String {
    let mut out = String::new();
    for camera in cameras {
        let fps: Vec<String> = camera.fps.iter().map(u32::to_string).collect();
        out.push_str(&format!(
            "{:<3} {:<8} {:<10} fps {:<18} zoom {}-{}x\n",
            camera.id,
            camera.facing,
            camera.sensor,
            fps.join(","),
            crate::config::number(camera.zoom_min),
            crate::config::number(camera.zoom_max)
        ));
        if sizes {
            for row in camera.sizes.chunks(8) {
                out.push_str(&format!("    {}\n", row.join(" ")));
            }
        }
    }
    out
}

/// A line for a waybar custom module (`return-type: json`): `alt` and
/// `class` carry the phase, for `format-icons` and the style sheet.
pub fn waybar(kind: Kind, status: Option<&Status>) -> String {
    let Some(status) = status else {
        return json!({ "text": "", "alt": "down", "class": "down", "tooltip": "The handset daemon is not running" })
            .to_string();
    };
    let phase = status.stream(kind).phase;
    let tooltip =
        format!("{}: {}\n{}\n{}", kind.title(), stream_line(kind, status), options(kind, status), status.device);
    json!({ "text": phase.as_str(), "alt": phase.as_str(), "class": phase.as_str(), "tooltip": tooltip }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn sample() -> Status {
        let mut config = Config::default();
        config.set("camera.zoom", "2").unwrap();
        config.set("camera.torch", "on").unwrap();
        Status { device: "phone:5555".into(), settings: config.settings(), ..Status::default() }
    }

    #[test]
    fn camera_options_read_naturally() {
        assert_eq!(camera_options(&sample()), "back, 1920x1080@30, landscape, zoom 2x, torch on");
    }

    #[test]
    fn waybar_lines_are_json() {
        let line: serde_json::Value = serde_json::from_str(&waybar(Kind::Camera, Some(&sample()))).unwrap();
        assert_eq!(line["class"], "off");
        assert!(line["tooltip"].as_str().unwrap().starts_with("Phone camera: off"));
        let down: serde_json::Value = serde_json::from_str(&waybar(Kind::Mic, None)).unwrap();
        assert_eq!(down["class"], "down");
    }
}
