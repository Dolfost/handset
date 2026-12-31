//! The v4l2loopback device the camera is fed into.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::config::Camera;

const SYSFS: &str = "/sys/devices/virtual/video4linux";

/// The device from the config, or the loopback device with the configured
/// label, or the only loopback device there is.
pub fn find(camera: &Camera) -> Result<PathBuf> {
    if let Some(sink) = &camera.sink {
        if !sink.exists() {
            bail!("{} does not exist; is v4l2loopback loaded?", sink.display());
        }
        return Ok(sink.clone());
    }
    let mut devices: Vec<(String, String)> = std::fs::read_dir(SYSFS)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let label = std::fs::read_to_string(entry.path().join("name")).ok()?;
            Some((name, label.trim().to_string()))
        })
        .collect();
    devices.sort();
    let pick = devices.iter().find(|(_, label)| *label == camera.label).or(match devices.as_slice() {
        [only] => Some(only),
        _ => None,
    });
    match pick {
        Some((name, _)) => Ok(Path::new("/dev").join(name)),
        None if devices.is_empty() => bail!("no v4l2loopback device; load the module (see the README)"),
        None => bail!("none of the loopback devices is labelled \"{}\"; set camera.sink to one of them", camera.label),
    }
}

/// The format scrcpy is writing, such as `1080x1920@30`. The loopback device
/// has one only while something feeds it.
pub fn format(device: &Path) -> Option<String> {
    let name = device.file_name()?;
    let text = std::fs::read_to_string(Path::new(SYSFS).join(name).join("format")).ok()?;
    parse_format(&text)
}

fn parse_format(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // "YU12:1080x1920@30"; a reader that asked for an odd frame interval
    // can leave a fraction after the @, which says nothing useful.
    let text = text.split_once(':').map_or(text, |(_, format)| format);
    Some(match text.split_once('@') {
        Some((size, fps)) if fps.contains('/') => size.to_string(),
        _ => text.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(parse_format("YU12:1080x1920@30\n").as_deref(), Some("1080x1920@30"));
        assert_eq!(parse_format("YU12:1080x1920@1/4294967295\n").as_deref(), Some("1080x1920"));
        assert_eq!(parse_format("\n"), None);
    }
}
