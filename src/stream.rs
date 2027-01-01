//! One supervisor per stream: it runs scrcpy while the stream is wanted,
//! starts it again when it ends on its own, and gives up after a few
//! failures in a row.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::audio::{self, VirtualMic};
use crate::config::Config;
use crate::hub::Hub;
use crate::proto::{Kind, Phase};
use crate::{adb, run, scrcpy, v4l2};

/// A stream that stayed live this long has recovered; failures before it no
/// longer count.
const STABLE: Duration = Duration::from_secs(30);

/// How often the phone is asked whether the camera or the microphone is
/// switched off on it. Nothing else tells: a blocked camera stops sending
/// frames to the scrcpy that had it and sends black ones to the next, and a
/// blocked microphone sends silence.
const BLOCK_CHECK: Duration = Duration::from_secs(3);

enum End {
    /// Stopped because it was turned off, or has to restart with new options.
    Stopped,
    /// Nothing a retry would fix: no loopback device, no scrcpy.
    Broken(String),
    /// The phone does not answer on adb.
    Unreachable(String),
    /// scrcpy ended on its own, after being live for some time or never.
    Died { reason: String, live: Option<Duration> },
    /// Access to the camera or the microphone is switched off on the phone.
    Blocked { serial: String },
}

pub fn supervise(hub: Arc<Hub>, kind: Kind) {
    let mut mic: Option<VirtualMic> = None;
    let mut mic_error = String::new();
    let mut failures = 0u32;
    // The epoch the failures were counted under, and whether the stream has
    // been live under it.
    let mut session = (0u64, false);

    loop {
        if kind == Kind::Mic && !mic.as_mut().is_some_and(VirtualMic::alive) {
            mic = match VirtualMic::start(&hub.config().mic) {
                Ok(mic) => Some(mic),
                Err(error) => {
                    let error = format!("{error:#}");
                    if error != mic_error {
                        eprintln!("handset: mic: {error}");
                        mic_error = error;
                    }
                    None
                }
            };
        }

        let Some((epoch, config)) = hub.wanted(kind, Duration::from_secs(5)) else {
            if hub.is_shutdown() {
                return;
            }
            continue;
        };
        if session.0 != epoch {
            session = (epoch, false);
            failures = 0;
        }

        hub.phase(kind, Phase::Connecting, None);
        let (reason, live) = match run(&hub, kind, epoch, &config, mic.as_mut()) {
            End::Stopped => {
                hub.stopped(kind);
                continue;
            }
            End::Broken(reason) => {
                hub.fail(kind, epoch, reason);
                continue;
            }
            // Right after being turned on there is no point in trying a
            // phone that is not there again and again; mid-session it may
            // just be between networks.
            End::Unreachable(reason) if !session.1 => {
                hub.fail(kind, epoch, reason);
                continue;
            }
            End::Unreachable(reason) => (reason, None),
            // Not a failure: the stream waits until the switch is back on.
            End::Blocked { serial } => {
                let reason = format!("{} access is switched off on the phone", kind.sensor_name());
                eprintln!("handset: {kind}: {reason}; waiting");
                hub.block(kind, &reason);
                while hub.current(kind, epoch) && adb::sensor_blocked(&serial, kind.sensor()) == Some(true) {
                    hub.pause(kind, epoch, BLOCK_CHECK);
                }
                if !hub.current(kind, epoch) {
                    hub.stopped(kind);
                }
                continue;
            }
            End::Died { reason, live } => (reason, live),
        };

        session.1 |= live.is_some();
        if live.is_some_and(|live| live >= STABLE) {
            failures = 0;
        }
        failures += 1;
        if failures >= config.retry.attempts.max(1) {
            hub.fail(kind, epoch, reason);
            continue;
        }
        eprintln!("handset: {kind}: {reason}; starting again");
        hub.phase(kind, Phase::Retrying, Some(reason));
        let delay = (1u64 << (failures - 1).min(6)).min(config.retry.max_delay.max(1));
        hub.pause(kind, epoch, Duration::from_secs(delay));
    }
}

fn run(hub: &Hub, kind: Kind, epoch: u64, config: &Config, mut mic: Option<&mut VirtualMic>) -> End {
    let progress = |text: &str| {
        if hub.current(kind, epoch) {
            hub.phase(kind, Phase::Connecting, Some(text.to_string()));
        }
    };
    let serial = match adb::ensure(&config.device, &progress) {
        Ok(serial) => serial,
        Err(error) => return End::Unreachable(format!("{error:#}")),
    };
    if !hub.current(kind, epoch) {
        return End::Stopped;
    }
    if adb::sensor_blocked(&serial, kind.sensor()) == Some(true) {
        return End::Blocked { serial };
    }

    let mut command = Command::new(scrcpy::program());
    let mut sink: Option<PathBuf> = None;
    match kind {
        Kind::Camera => {
            let device = match v4l2::find(&config.camera) {
                Ok(device) => device,
                Err(error) => return End::Broken(format!("{error:#}")),
            };
            hub.video_device(device.display().to_string());
            command.args(scrcpy::camera_args(&serial, &config.camera, &device));
            sink = Some(device);
        }
        Kind::Mic => {
            if mic.is_none() {
                return End::Broken("the PipeWire microphone could not be created (is pw-loopback installed?)".into());
            }
            command.args(scrcpy::mic_args(&serial, &config.mic));
            audio::route(&mut command, &config.mic);
        }
    }
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    run::die_with_parent(&mut command);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return End::Broken(format!("cannot run {}: {error}", scrcpy::program())),
    };
    progress("starting scrcpy");

    let (lines, incoming) = mpsc::channel();
    for pipe in [
        child.stdout.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
        child.stderr.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let lines = lines.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                eprintln!("[{kind}] {line}");
                let _ = lines.send(line);
            }
        });
    }
    drop(lines);

    let started = Instant::now();
    let mut reason: Option<String> = None;
    let mut live_since: Option<Instant> = None;
    let mut probe_at = started;
    let mut block_check_at = started + BLOCK_CHECK;
    loop {
        note_complaints(&incoming, &mut reason);

        if let Ok(Some(status)) = child.try_wait() {
            // The readers may still be handing over the last lines.
            std::thread::sleep(Duration::from_millis(100));
            note_complaints(&incoming, &mut reason);
            let reason = reason.unwrap_or_else(|| format!("scrcpy ended ({status})"));
            return End::Died { reason, live: live_since.map(|since| since.elapsed()) };
        }
        if !hub.current(kind, epoch) {
            run::stop(&mut child);
            return End::Stopped;
        }
        // PipeWire restarting takes the microphone with it, and scrcpy would
        // go on playing into nothing.
        if let Some(mic) = mic.as_deref_mut()
            && !mic.alive()
        {
            run::stop(&mut child);
            return End::Died {
                reason: "the PipeWire microphone went away".into(),
                live: live_since.map(|since| since.elapsed()),
            };
        }

        if Instant::now() >= block_check_at {
            if adb::sensor_blocked(&serial, kind.sensor()) == Some(true) {
                run::stop(&mut child);
                return End::Blocked { serial };
            }
            block_check_at = Instant::now() + BLOCK_CHECK;
        }
        if live_since.is_none() && Instant::now() >= probe_at {
            probe_at = Instant::now() + Duration::from_millis(400);
            let live = match kind {
                Kind::Camera => sink.as_deref().and_then(|sink| feeding(child.id(), sink, started.elapsed())),
                // Without pw-link there is no telling; scrcpy surviving its
                // first seconds is the best sign there is.
                Kind::Mic => match mic.as_deref().and_then(VirtualMic::fed) {
                    Some(fed) => fed.then(String::new),
                    None => (started.elapsed() > Duration::from_secs(3)).then(String::new),
                },
            };
            if let Some(detail) = live {
                live_since = Some(Instant::now());
                hub.phase(kind, Phase::Live, Some(detail).filter(|detail| !detail.is_empty()));
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn note_complaints(incoming: &Receiver<String>, reason: &mut Option<String>) {
    for line in incoming.try_iter() {
        if let Some(complaint) = scrcpy::complaint(&line) {
            *reason = Some(complaint);
        }
    }
}

/// The format the loopback device carries, once this scrcpy has it open.
/// scrcpy opens the device when the first frame arrives, and the format of an
/// earlier writer may linger while an application holds the device. A scrcpy
/// behind a wrapper that stays in between has its files out of sight; for
/// that one a format after a few seconds has to do.
fn feeding(pid: u32, sink: &Path, running: Duration) -> Option<String> {
    let open = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .ok()?
        .flatten()
        .any(|fd| std::fs::read_link(fd.path()).is_ok_and(|target| target == sink));
    if open || running > Duration::from_secs(8) { v4l2::format(sink) } else { None }
}
