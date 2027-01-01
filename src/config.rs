//! The config file and the options that can change while the daemon runs.
//!
//! Everything lives in one `Config`. The file gives the defaults; `set`
//! changes one option by its dotted key (`camera.zoom`), and the daemon keeps
//! those changes in a state file so they survive a restart.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Config {
    pub device: Device,
    pub camera: Camera,
    pub mic: Mic,
    pub retry: Retry,
    pub menu: Menu,
    pub screen: Screen,
    /// Send a desktop notification when a stream gives up.
    pub notify: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Device {
    /// Host name or address for adb over TCP. Without one the phone is
    /// expected on USB.
    pub address: Option<String>,
    pub port: u16,
    /// The USB serial, when more than one device is plugged in.
    pub serial: Option<String>,
}

impl Default for Device {
    fn default() -> Self {
        Self { address: None, port: 5555, serial: None }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Camera {
    /// The v4l2loopback device to feed, such as /dev/video11. Without one,
    /// the loopback device labelled `label` is used, or else the first one.
    pub sink: Option<PathBuf>,
    pub label: String,
    /// A camera id from `handset cameras`; wins over `facing`.
    pub id: Option<String>,
    pub facing: Facing,
    pub size: Option<String>,
    pub fps: Option<u32>,
    pub orientation: Orientation,
    pub mirror: bool,
    pub zoom: Option<f32>,
    pub torch: bool,
    pub codec: String,
    pub bit_rate: Option<String>,
    /// Start the camera together with the daemon.
    pub autostart: bool,
    /// More arguments for scrcpy.
    pub extra_args: Vec<String>,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            sink: None,
            label: "Phone Camera".into(),
            id: None,
            facing: Facing::Back,
            size: Some("1920x1080".into()),
            fps: Some(30),
            orientation: Orientation::Landscape,
            mirror: false,
            zoom: None,
            torch: false,
            codec: "h264".into(),
            bit_rate: Some("16M".into()),
            autostart: false,
            extra_args: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Mic {
    /// One of scrcpy's microphone sources.
    pub source: String,
    /// The PipeWire node name of the microphone applications see.
    pub name: String,
    pub description: String,
    pub codec: String,
    pub bit_rate: Option<String>,
    /// scrcpy's audio buffer in milliseconds: lower is less delay and more
    /// glitches.
    pub buffer: u32,
    pub autostart: bool,
    pub extra_args: Vec<String>,
}

impl Default for Mic {
    fn default() -> Self {
        Self {
            source: "mic".into(),
            name: "handset-mic".into(),
            description: "Phone Microphone".into(),
            codec: "opus".into(),
            bit_rate: None,
            buffer: 50,
            autostart: false,
            extra_args: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Retry {
    /// Failed starts in a row before a stream gives up.
    pub attempts: u32,
    /// Longest pause between attempts, in seconds.
    pub max_delay: u64,
}

impl Default for Retry {
    fn default() -> Self {
        Self { attempts: 6, max_delay: 15 }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Menu {
    /// A dmenu-style launcher and its arguments, such as
    /// `["rofi", "-dmenu"]`. Without one, the first installed of a list of
    /// known launchers is used.
    pub command: Vec<String>,
    /// The option of that launcher that takes the prompt text.
    pub prompt_flag: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Screen {
    /// Arguments `handset screen` always gives scrcpy, such as
    /// `["--turn-screen-off"]`.
    pub extra_args: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Facing {
    Back,
    Front,
    External,
}

impl Facing {
    pub const ALL: [Self; 3] = [Self::Back, Self::Front, Self::External];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Back => "back",
            Self::Front => "front",
            Self::External => "external",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Orientation {
    Landscape,
    Portrait,
    LandscapeFlipped,
    PortraitFlipped,
}

impl Orientation {
    pub const ALL: [Self; 4] = [Self::Landscape, Self::Portrait, Self::LandscapeFlipped, Self::PortraitFlipped];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Landscape => "landscape",
            Self::Portrait => "portrait",
            Self::LandscapeFlipped => "landscape-flipped",
            Self::PortraitFlipped => "portrait-flipped",
        }
    }

    /// Clockwise rotation of the sensor's landscape frame.
    pub fn degrees(self) -> u32 {
        match self {
            Self::Landscape => 0,
            Self::Portrait => 90,
            Self::LandscapeFlipped => 180,
            Self::PortraitFlipped => 270,
        }
    }
}

pub const MIC_SOURCES: [&str; 5] =
    ["mic", "mic-unprocessed", "mic-camcorder", "mic-voice-recognition", "mic-voice-communication"];

/// An option that `handset set` and the menu can change.
pub struct Key {
    pub name: &'static str,
    pub about: &'static str,
}

pub const KEYS: [Key; 9] = [
    Key { name: "camera.id", about: "camera id from `handset cameras`, or `auto` to go by facing" },
    Key { name: "camera.facing", about: "back, front or external" },
    Key { name: "camera.size", about: "capture size such as 1920x1080, or `auto`" },
    Key { name: "camera.fps", about: "frame rate, or `auto`" },
    Key { name: "camera.orientation", about: "landscape, portrait, landscape-flipped or portrait-flipped" },
    Key { name: "camera.mirror", about: "on or off: flip the picture horizontally" },
    Key { name: "camera.zoom", about: "zoom factor such as 2, or `auto`" },
    Key { name: "camera.torch", about: "on or off" },
    Key {
        name: "mic.source",
        about: "mic, mic-unprocessed, mic-camcorder, mic-voice-recognition or mic-voice-communication",
    },
];

/// Which stream has to restart for a key to take effect.
pub fn stream_of(key: &str) -> Option<crate::proto::Kind> {
    match key.split_once('.')?.0 {
        "camera" => Some(crate::proto::Kind::Camera),
        "mic" => Some(crate::proto::Kind::Mic),
        _ => None,
    }
}

fn unset(value: &str) -> bool {
    matches!(value, "" | "auto" | "default" | "none")
}

fn flag(value: &str) -> Result<bool> {
    match value {
        "on" | "true" | "yes" | "1" => Ok(true),
        "off" | "false" | "no" | "0" => Ok(false),
        _ => bail!("expected on or off, got `{value}`"),
    }
}

fn show<T: fmt::Display>(value: &Option<T>) -> String {
    value.as_ref().map_or_else(|| "auto".into(), T::to_string)
}

fn on_off(value: bool) -> String {
    if value { "on" } else { "off" }.into()
}

/// 2 for 2.0, 0.6 for 0.6.
pub fn number(value: f32) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl Config {
    pub fn get(&self, key: &str) -> Option<String> {
        let camera = &self.camera;
        Some(match key {
            "camera.id" => show(&camera.id),
            "camera.facing" => camera.facing.as_str().into(),
            "camera.size" => show(&camera.size),
            "camera.fps" => show(&camera.fps),
            "camera.orientation" => camera.orientation.as_str().into(),
            "camera.mirror" => on_off(camera.mirror),
            "camera.zoom" => camera.zoom.map_or_else(|| "auto".into(), number),
            "camera.torch" => on_off(camera.torch),
            "mic.source" => self.mic.source.clone(),
            _ => return None,
        })
    }

    pub fn set(&mut self, key: &str, value: &str) -> Result<()> {
        let value = value.trim();
        let camera = &mut self.camera;
        match key {
            "camera.id" => camera.id = (!unset(value)).then(|| value.to_string()),
            "camera.facing" => {
                camera.facing = *Facing::ALL
                    .iter()
                    .find(|f| f.as_str() == value)
                    .with_context(|| format!("expected back, front or external, got `{value}`"))?;
            }
            "camera.size" => {
                camera.size = if unset(value) {
                    None
                } else {
                    let ok = value
                        .split_once('x')
                        .is_some_and(|(w, h)| w.parse::<u32>().is_ok() && h.parse::<u32>().is_ok());
                    if !ok {
                        bail!("expected a size such as 1920x1080, got `{value}`");
                    }
                    Some(value.to_string())
                };
            }
            "camera.fps" => {
                camera.fps = if unset(value) {
                    None
                } else {
                    Some(
                        value
                            .parse()
                            .ok()
                            .filter(|fps| *fps > 0)
                            .with_context(|| format!("expected a frame rate, got `{value}`"))?,
                    )
                };
            }
            "camera.orientation" => {
                camera.orientation = *Orientation::ALL.iter().find(|o| o.as_str() == value).with_context(|| {
                    format!("expected landscape, portrait, landscape-flipped or portrait-flipped, got `{value}`")
                })?;
            }
            "camera.mirror" => camera.mirror = flag(value)?,
            "camera.zoom" => {
                camera.zoom = if unset(value) {
                    None
                } else {
                    // "2x" and a decimal comma are what the menu and some locales produce.
                    let text = value.trim_end_matches(['x', '×']).replace(',', ".");
                    Some(
                        text.parse()
                            .ok()
                            .filter(|zoom: &f32| *zoom > 0.0)
                            .with_context(|| format!("expected a zoom factor, got `{value}`"))?,
                    )
                };
            }
            "camera.torch" => camera.torch = flag(value)?,
            "mic.source" => {
                if !MIC_SOURCES.contains(&value) {
                    bail!("expected one of {}, got `{value}`", MIC_SOURCES.join(", "));
                }
                self.mic.source = value.to_string();
            }
            _ => bail!("unknown option `{key}`; `handset get` lists them"),
        }
        Ok(())
    }

    /// Every changeable option with its current value.
    pub fn settings(&self) -> BTreeMap<String, String> {
        KEYS.iter().filter_map(|key| Some((key.name.to_string(), self.get(key.name)?))).collect()
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).filter(|dir| !dir.is_empty()).map_or_else(|| home().join(fallback), PathBuf::from)
}

/// The user's config file, then the machine's.
pub fn config_paths() -> [PathBuf; 2] {
    [xdg("XDG_CONFIG_HOME", ".config").join("handset/config.toml"), PathBuf::from("/etc/handset/config.toml")]
}

pub fn state_path() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("handset/state.json")
}

pub fn socket_path() -> PathBuf {
    if let Some(path) = std::env::var_os("HANDSET_SOCKET").filter(|path| !path.is_empty()) {
        return PathBuf::from(path);
    }
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| PathBuf::from(format!("/tmp/handset-{}", unsafe { libc::getuid() })), PathBuf::from)
        .join("handset.sock")
}

pub fn parse(text: &str) -> Result<Config> {
    Ok(toml::from_str(text)?)
}

/// The file given, or the first default one that exists, or the defaults.
pub fn load(explicit: Option<&Path>) -> Result<(Config, Option<PathBuf>)> {
    let path = match explicit {
        Some(path) => Some(path.to_path_buf()),
        None => config_paths().into_iter().find(|path| path.exists()),
    };
    let Some(path) = path else { return Ok((Config::default(), None)) };
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let config = parse(&text).with_context(|| format!("in {}", path.display()))?;
    Ok((config, Some(path)))
}

/// The options changed at run time, by key.
pub type Overrides = BTreeMap<String, String>;

pub fn load_overrides(path: &Path) -> Overrides {
    std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

pub fn save_overrides(path: &Path, overrides: &Overrides) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(overrides)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let config = parse(include_str!("../contrib/config.toml")).unwrap();
        assert_eq!(config.device.address.as_deref(), Some("phone"));
        assert_eq!(config.camera.orientation, Orientation::Portrait);
    }

    #[test]
    fn unknown_keys_are_refused() {
        assert!(parse("[camera]\nfacing = \"back\"\nzom = 2\n").is_err());
    }

    #[test]
    fn set_and_get_round_trip() {
        let mut config = Config::default();
        for (key, value) in [
            ("camera.id", "3"),
            ("camera.facing", "front"),
            ("camera.size", "1280x720"),
            ("camera.fps", "24"),
            ("camera.orientation", "portrait-flipped"),
            ("camera.mirror", "on"),
            ("camera.zoom", "0.6"),
            ("camera.torch", "on"),
            ("mic.source", "mic-unprocessed"),
        ] {
            config.set(key, value).unwrap();
            assert_eq!(config.get(key).as_deref(), Some(value), "{key}");
        }
        assert_eq!(config.settings().len(), KEYS.len());
    }

    #[test]
    fn auto_clears_an_option() {
        let mut config = Config::default();
        config.set("camera.size", "auto").unwrap();
        config.set("camera.zoom", "2x").unwrap();
        assert_eq!(config.camera.size, None);
        assert_eq!(config.camera.zoom, Some(2.0));
        config.set("camera.zoom", "1,5").unwrap();
        assert_eq!(config.get("camera.zoom").as_deref(), Some("1.5"));
    }

    #[test]
    fn bad_values_are_refused() {
        let mut config = Config::default();
        assert!(config.set("camera.size", "big").is_err());
        assert!(config.set("camera.fps", "0").is_err());
        assert!(config.set("camera.zoom", "-1").is_err());
        assert!(config.set("camera.facing", "up").is_err());
        assert!(config.set("mic.source", "output").is_err());
        assert!(config.set("camera.nope", "1").is_err());
        assert_eq!(config, Config::default());
    }
}
