//! The phone's microphone as a PipeWire source.
//!
//! scrcpy can only play the microphone, so it is given a sink of its own to
//! play into, and `pw-loopback` carries that sink's sound to a source that
//! applications record from. The pair exists for as long as the daemon runs,
//! whether the microphone is on or not, so an application that has the phone
//! selected as its microphone keeps it selected.

use std::process::{Child, Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result};

use crate::config::Mic;
use crate::run;

pub struct VirtualMic {
    child: Child,
    sink: String,
}

/// The sink scrcpy plays into, named after the source.
pub fn sink_name(mic: &Mic) -> String {
    format!("{}-sink", mic.name)
}

fn props(class: &str, name: &str, description: &str) -> String {
    let description = description.replace(['"', '\\'], "");
    format!("media.class={class} node.name={name} node.description=\"{description}\" audio.position=[FL FR]")
}

impl VirtualMic {
    pub fn start(mic: &Mic) -> Result<Self> {
        let sink = sink_name(mic);
        let mut command = Command::new("pw-loopback");
        command
            .arg(format!("--name={}", mic.name))
            .arg(format!(
                "--capture-props={}",
                props("Audio/Sink", &sink, &format!("{} (from the phone)", mic.description))
            ))
            .arg(format!("--playback-props={}", props("Audio/Source", &mic.name, &mic.description)))
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        run::die_with_parent(&mut command);
        let child = command.spawn().context("cannot run pw-loopback; is PipeWire installed?")?;
        Ok(Self { child, sink })
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Whether something is playing into the sink, which is to say whether
    /// scrcpy has got as far as producing sound. `None` when that cannot be
    /// told.
    pub fn fed(&self) -> Option<bool> {
        let out = run::capture(Command::new("pw-link").args(["--links", "--input"]), Duration::from_secs(3)).ok()?;
        out.success.then(|| linked(&out.text, &self.sink))
    }
}

impl Drop for VirtualMic {
    fn drop(&mut self) {
        run::stop(&mut self.child);
    }
}

/// Makes a command play into the sink. scrcpy's SDL picks PipeWire or its
/// PulseAudio server, and each has its own way to be told the target.
pub fn route(command: &mut Command, mic: &Mic) {
    let sink = sink_name(mic);
    command.env("PIPEWIRE_NODE", &sink).env("PULSE_SINK", &sink);
}

/// Reads `pw-link --links --input`, where each input port is followed by the
/// ports feeding it:
///
/// ```text
/// handset-mic-sink:playback_FL
///   |<- scrcpy:output_FL
/// ```
fn linked(listing: &str, sink: &str) -> bool {
    let port = format!("{sink}:");
    let mut ours = false;
    for line in listing.lines() {
        if line.starts_with(char::is_whitespace) {
            if ours && line.trim_start().starts_with("|<-") {
                return true;
            }
        } else {
            ours = line.starts_with(&port);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_feeder() {
        let listing = "\
WEBRTC VoiceEngine:input_FL
  |<- easyeffects_source:capture_FL
handset-mic-sink:playback_FL
  |<- scrcpy:output_FL
handset-mic-sink:playback_FR
  |<- scrcpy:output_FR
";
        assert!(linked(listing, "handset-mic-sink"));
        assert!(!linked(listing, "other-sink"));
        assert!(!linked("handset-mic-sink:playback_FL\nother:input_FL\n  |<- scrcpy:output_FL\n", "handset-mic-sink"));
    }

    #[test]
    fn descriptions_cannot_break_the_props() {
        assert!(!props("Audio/Source", "mic", "My \"phone\"").contains("\"phone\""));
    }
}
