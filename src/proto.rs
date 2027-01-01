//! What the daemon and its clients say to each other: one JSON object per
//! line over the Unix socket, a request and then its reply. After
//! `subscribe` the daemon keeps sending a reply on every change.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Camera,
    Mic,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Mic => "mic",
        }
    }

    /// Android's number for the sensor behind the stream, in its sensor
    /// privacy service.
    pub fn sensor(self) -> u32 {
        match self {
            Self::Camera => 2,
            Self::Mic => 1,
        }
    }

    pub fn sensor_name(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Mic => "microphone",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Camera => "Phone camera",
            Self::Mic => "Phone microphone",
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    On,
    Off,
    Toggle,
    Restart,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Request {
    Status,
    Subscribe,
    Stream {
        stream: Kind,
        action: Action,
    },
    /// Several options at once restart a stream once.
    Set {
        options: BTreeMap<String, String>,
    },
    /// Back to the config file's value, for one option or for all.
    Reset {
        key: Option<String>,
    },
    Cameras {
        refresh: bool,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Reply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cameras: Option<Vec<CameraInfo>>,
}

impl Reply {
    pub fn error(message: impl fmt::Display) -> Self {
        Self { error: Some(message.to_string()), ..Self::default() }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    #[default]
    Off,
    /// Reaching the phone and starting scrcpy.
    Connecting,
    /// Frames or sound are arriving.
    Live,
    /// The stream ended on its own and is about to be started again.
    Retrying,
    /// Camera or microphone access is switched off on the phone. Starts by
    /// itself when it is back on.
    Blocked,
    /// Gave up; `on` or `toggle` tries again.
    Failed,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Connecting => "connecting",
            Self::Live => "live",
            Self::Retrying => "retrying",
            Self::Blocked => "blocked",
            Self::Failed => "failed",
        }
    }

    /// Whether the stream is on or on its way there.
    pub fn running(self) -> bool {
        matches!(self, Self::Connecting | Self::Live | Self::Retrying | Self::Blocked)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct StreamStatus {
    pub phase: Phase,
    /// Why it is retrying or failed, or what it is doing while connecting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Unix time the phase began.
    pub since: u64,
    /// Restarts since the stream was last turned on.
    pub restarts: u32,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Status {
    /// What adb talks to: `host:port`, or `usb`.
    pub device: String,
    pub camera: StreamStatus,
    pub mic: StreamStatus,
    /// The camera's video device, once it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_device: Option<String>,
    pub settings: BTreeMap<String, String>,
    /// The options that differ from the config file.
    pub changed: Vec<String>,
}

impl Status {
    pub fn stream(&self, kind: Kind) -> &StreamStatus {
        match kind {
            Kind::Camera => &self.camera,
            Kind::Mic => &self.mic,
        }
    }

    pub fn setting(&self, key: &str) -> &str {
        self.settings.get(key).map_or("", String::as_str)
    }
}

/// A camera of the phone, as scrcpy lists it.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct CameraInfo {
    pub id: String,
    pub facing: String,
    /// The sensor's full size.
    pub sensor: String,
    pub fps: Vec<u32>,
    pub zoom_min: f32,
    pub zoom_max: f32,
    pub sizes: Vec<String>,
}
