//! The daemon's state: what each stream should be doing and what it is
//! doing, the options, and a version that subscribers wait on.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;

use crate::adb;
use crate::config::{self, Config, Overrides};
use crate::proto::{Action, CameraInfo, Kind, Phase, Status, StreamStatus};
use crate::run;

#[derive(Default)]
struct Slot {
    /// Whether the user wants the stream on.
    wanted: bool,
    /// Bumped whenever the running scrcpy no longer matches what is wanted,
    /// which makes its supervisor stop it and start over.
    epoch: u64,
    status: StreamStatus,
}

struct Inner {
    /// The config file as read.
    base: Config,
    /// The config file with the run-time changes on top.
    config: Config,
    overrides: Overrides,
    camera: Slot,
    mic: Slot,
    video_device: Option<String>,
    cameras: Option<Vec<CameraInfo>>,
    version: u64,
    shutdown: bool,
}

impl Inner {
    fn slot(&mut self, kind: Kind) -> &mut Slot {
        match kind {
            Kind::Camera => &mut self.camera,
            Kind::Mic => &mut self.mic,
        }
    }

    fn status(&self) -> Status {
        Status {
            device: adb::target(&self.config.device).unwrap_or_else(|| "usb".into()),
            camera: self.camera.status.clone(),
            mic: self.mic.status.clone(),
            video_device: self.video_device.clone(),
            settings: self.config.settings(),
            changed: self.overrides.keys().cloned().collect(),
        }
    }
}

pub struct Hub {
    inner: Mutex<Inner>,
    changed: Condvar,
    state_path: PathBuf,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// The config with the overrides that still make sense; the rest are dropped.
fn apply(base: &Config, overrides: &mut Overrides) -> Config {
    let mut config = base.clone();
    overrides.retain(|key, value| match config.set(key, value) {
        Ok(()) => true,
        Err(error) => {
            eprintln!("handset: dropping the saved {key}: {error}");
            false
        }
    });
    config
}

impl Hub {
    pub fn new(base: Config, state_path: PathBuf) -> Self {
        let mut overrides = config::load_overrides(&state_path);
        let config = apply(&base, &mut overrides);
        // A saved value the config file now agrees with is no longer a change.
        overrides.retain(|key, _| base.get(key) != config.get(key));
        let mut inner = Inner {
            base,
            config,
            overrides,
            camera: Slot::default(),
            mic: Slot::default(),
            video_device: None,
            cameras: None,
            version: 0,
            shutdown: false,
        };
        for kind in [Kind::Camera, Kind::Mic] {
            inner.slot(kind).status.since = now();
        }
        inner.camera.wanted = inner.config.camera.autostart;
        inner.mic.wanted = inner.config.mic.autostart;
        Self { inner: Mutex::new(inner), changed: Condvar::new(), state_path }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn publish(&self, mut inner: MutexGuard<'_, Inner>) {
        inner.version += 1;
        drop(inner);
        self.changed.notify_all();
    }

    pub fn status(&self) -> (u64, Status) {
        let inner = self.lock();
        (inner.version, inner.status())
    }

    /// Blocks until the state differs from version `seen`, or the daemon is
    /// shutting down, which gives `None`.
    pub fn next_status(&self, seen: u64) -> Option<(u64, Status)> {
        let mut inner = self.lock();
        while inner.version == seen && !inner.shutdown {
            inner = self.changed.wait(inner).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        (!inner.shutdown).then(|| (inner.version, inner.status()))
    }

    pub fn config(&self) -> Config {
        self.lock().config.clone()
    }

    pub fn shutdown(&self) {
        let mut inner = self.lock();
        inner.shutdown = true;
        self.publish(inner);
    }

    pub fn act(&self, kind: Kind, action: Action) {
        let mut inner = self.lock();
        let slot = inner.slot(kind);
        let on = match action {
            Action::On | Action::Restart => true,
            Action::Off => false,
            Action::Toggle => !slot.wanted,
        };
        if on && (!slot.wanted || action == Action::Restart) {
            slot.epoch += 1;
            slot.status.restarts = 0;
        }
        slot.wanted = on;
        self.publish(inner);
    }

    /// Changes options, all or none of them, remembers them, and restarts
    /// the streams they are for.
    pub fn set(&self, options: &BTreeMap<String, String>) -> Result<()> {
        let mut inner = self.lock();
        let mut config = inner.config.clone();
        for (key, value) in options {
            config.set(key, value)?;
        }
        let mut touched = Vec::new();
        for key in options.keys() {
            let after = config.get(key);
            touched.push((key.clone(), inner.config.get(key) != after));
            match after {
                Some(after) if inner.base.get(key).as_ref() != Some(&after) => {
                    inner.overrides.insert(key.clone(), after)
                }
                _ => inner.overrides.remove(key),
            };
        }
        inner.config = config;
        self.settle(inner, &touched)
    }

    /// Puts one option, or all of them, back to the config file's value.
    pub fn reset(&self, key: Option<&str>) -> Result<()> {
        let mut inner = self.lock();
        let keys: Vec<String> = match key {
            Some(key) => {
                if inner.base.get(key).is_none() {
                    anyhow::bail!("unknown option `{key}`; `handset get` lists them");
                }
                vec![key.to_string()]
            }
            None => inner.overrides.keys().cloned().collect(),
        };
        let mut touched = Vec::new();
        for key in keys {
            let before = inner.config.get(&key);
            inner.overrides.remove(&key);
            if let Some(value) = inner.base.get(&key) {
                let _ = inner.config.set(&key, &value);
            }
            let changed = before != inner.config.get(&key);
            touched.push((key, changed));
        }
        self.settle(inner, &touched)
    }

    fn settle(&self, mut inner: MutexGuard<'_, Inner>, touched: &[(String, bool)]) -> Result<()> {
        for (key, changed) in touched {
            if let (true, Some(kind)) = (*changed, config::stream_of(key)) {
                let slot = inner.slot(kind);
                if slot.wanted {
                    slot.epoch += 1;
                }
            }
        }
        let saved = config::save_overrides(&self.state_path, &inner.overrides);
        self.publish(inner);
        saved
    }

    pub fn cameras(&self) -> Option<Vec<CameraInfo>> {
        self.lock().cameras.clone()
    }

    pub fn set_cameras(&self, cameras: Vec<CameraInfo>) {
        self.lock().cameras = Some(cameras);
    }

    // What follows is for the supervisors.

    /// Waits until the stream is wanted and returns the epoch to run under
    /// with the config of that moment. `None` after `patience` without it
    /// being wanted, or on shutdown; `is_shutdown` tells the two apart.
    pub fn wanted(&self, kind: Kind, patience: Duration) -> Option<(u64, Config)> {
        let mut inner = self.lock();
        if !inner.slot(kind).wanted && !inner.shutdown {
            inner = self.changed.wait_timeout(inner, patience).unwrap_or_else(|poisoned| poisoned.into_inner()).0;
        }
        if inner.shutdown || !inner.slot(kind).wanted {
            return None;
        }
        Some((inner.slot(kind).epoch, inner.config.clone()))
    }

    pub fn is_shutdown(&self) -> bool {
        self.lock().shutdown
    }

    /// Whether the scrcpy started under `epoch` is still what is wanted.
    pub fn current(&self, kind: Kind, epoch: u64) -> bool {
        let mut inner = self.lock();
        let shutdown = inner.shutdown;
        let slot = inner.slot(kind);
        slot.wanted && slot.epoch == epoch && !shutdown
    }

    /// Sleeps, but not past the moment `epoch` stops being current.
    pub fn pause(&self, kind: Kind, epoch: u64, time: Duration) {
        let deadline = std::time::Instant::now() + time;
        let mut inner = self.lock();
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let shutdown = inner.shutdown;
            let slot = inner.slot(kind);
            if left.is_zero() || shutdown || !slot.wanted || slot.epoch != epoch {
                return;
            }
            inner = self.changed.wait_timeout(inner, left).unwrap_or_else(|poisoned| poisoned.into_inner()).0;
        }
    }

    pub fn phase(&self, kind: Kind, phase: Phase, detail: Option<String>) {
        let mut inner = self.lock();
        let status = &mut inner.slot(kind).status;
        if status.phase == phase && status.detail == detail {
            return;
        }
        if status.phase != phase {
            status.since = now();
        }
        if phase == Phase::Retrying {
            status.restarts += 1;
        }
        status.phase = phase;
        status.detail = detail;
        self.publish(inner);
    }

    /// Off, unless the stream was turned back on in the meantime.
    pub fn stopped(&self, kind: Kind) {
        if !self.lock().slot(kind).wanted {
            self.phase(kind, Phase::Off, None);
        }
    }

    /// Gives up on a stream until it is turned on again.
    pub fn fail(&self, kind: Kind, epoch: u64, reason: String) {
        let notify = {
            let mut inner = self.lock();
            let slot = inner.slot(kind);
            if slot.epoch != epoch {
                // Turned on again while this attempt was failing.
                return;
            }
            slot.wanted = false;
            inner.config.notify != Some(false)
        };
        eprintln!("handset: {kind}: giving up: {reason}");
        if notify {
            self.notify(&format!("{} stopped", kind.title()), &reason);
        }
        self.phase(kind, Phase::Failed, Some(reason));
    }

    /// The phone has the sensor switched off; the stream waits for it.
    pub fn block(&self, kind: Kind, reason: &str) {
        let notify = {
            let mut inner = self.lock();
            inner.slot(kind).status.phase != Phase::Blocked && inner.config.notify != Some(false)
        };
        if notify {
            self.notify(&format!("{} blocked", kind.title()), reason);
        }
        self.phase(kind, Phase::Blocked, Some(reason.to_string()));
    }

    fn notify(&self, title: &str, body: &str) {
        if run::installed("notify-send") {
            let _ = Command::new("notify-send")
                .args(["--app-name=handset", "--icon=camera-web", title, body])
                .stdin(Stdio::null())
                .spawn()
                .and_then(|mut child| child.wait());
        }
    }

    pub fn video_device(&self, device: String) {
        let mut inner = self.lock();
        if inner.video_device.as_deref() != Some(&device) {
            inner.video_device = Some(device);
            self.publish(inner);
        }
    }
}
