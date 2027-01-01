//! Finding the phone on adb, over the network or on the cable.

use std::process::Command;
use std::time::Duration;

use anyhow::{Result, bail};

use crate::config::Device;
use crate::run;

const LIMIT: Duration = Duration::from_secs(8);

fn program() -> String {
    std::env::var("ADB").ok().filter(|adb| !adb.is_empty()).unwrap_or_else(|| "adb".into())
}

fn adb(args: &[&str]) -> Result<run::Output> {
    run::capture(Command::new(program()).args(args), LIMIT)
}

/// What adb calls the device over TCP.
pub fn target(device: &Device) -> Option<String> {
    device.address.as_ref().map(|address| format!("{address}:{}", device.port))
}

fn ready(serial: &str) -> bool {
    adb(&["-s", serial, "get-state"]).is_ok_and(|out| out.success && out.text.trim() == "device")
}

fn connect(target: &str) -> bool {
    let connected = |out: run::Output| out.text.contains("connected to");
    if adb(&["connect", target]).is_ok_and(connected) && ready(target) {
        return true;
    }
    // A connection left over from before the phone rebooted or changed
    // networks stays listed as offline until it is dropped.
    let _ = adb(&["disconnect", target]);
    adb(&["connect", target]).is_ok_and(connected) && ready(target)
}

/// The serials of the phones on the cable that have authorized this computer.
pub fn usb_devices(text: &str) -> Vec<String> {
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let (serial, state) = (words.next()?, words.next()?);
            // Network devices are listed as host:port, emulators aside.
            (state == "device" && !serial.contains(':') && !serial.starts_with("emulator-")).then(|| serial.to_string())
        })
        .collect()
}

fn usb(device: &Device) -> Result<Option<String>> {
    let listed = usb_devices(&adb(&["devices"])?.text);
    Ok(match &device.serial {
        Some(serial) => listed.into_iter().find(|listed| listed == serial),
        None => listed.into_iter().next(),
    })
}

/// Whether the phone has access to a sensor switched off (the "Camera access"
/// and "Mic access" quick settings): 2 is the camera, 1 the microphone. `None`
/// when the phone does not say.
pub fn sensor_blocked(serial: &str, sensor: u32) -> Option<bool> {
    let out = run::capture(
        Command::new(program()).args(["-s", serial, "shell", "dumpsys", "sensor_privacy"]),
        Duration::from_secs(4),
    )
    .ok()?;
    out.success.then(|| parse_sensor_blocked(&out.text, sensor))?
}

/// From `dumpsys sensor_privacy`, which lists the sensors whose switch has
/// ever been touched; a `state_type` of 1 is privacy on, the sensor blocked.
fn parse_sensor_blocked(text: &str, sensor: u32) -> Option<bool> {
    if !text.contains("SENSOR PRIVACY MANAGER STATE") {
        return None;
    }
    let mut current = None;
    let mut blocked = false;
    for line in text.lines().map(str::trim) {
        if let Some(number) = line.strip_prefix("sensor=") {
            current = number.parse::<u32>().ok();
        } else if current == Some(sensor) && line == "state_type=1" {
            blocked = true;
        }
    }
    Some(blocked)
}

/// Gets the phone answering on adb and returns the serial to give scrcpy.
///
/// adb listens on the network only after `adb tcpip`, which a reboot of the
/// phone undoes. When the phone does not answer there but is on the cable,
/// this turns it back on. `progress` is told what is going on.
pub fn ensure(device: &Device, progress: &dyn Fn(&str)) -> Result<String> {
    let Some(target) = target(device) else {
        return match usb(device)? {
            Some(serial) => Ok(serial),
            None => bail!("no phone on USB; plug it in and allow USB debugging"),
        };
    };

    progress(&format!("connecting to {target}"));
    if connect(&target) {
        return Ok(target);
    }

    let Some(serial) = usb(device)? else {
        bail!("{target} does not answer on adb; plug the phone in once so it can be turned on");
    };
    progress("turning on adb over the network through the cable");
    let port = device.port.to_string();
    let out = adb(&["-s", &serial, "tcpip", &port])?;
    if !out.success {
        bail!("adb tcpip failed: {}", out.text.trim());
    }
    // adbd restarts on the phone and takes a moment to listen.
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(700));
        if connect(&target) {
            return Ok(target);
        }
    }
    bail!("{target} still does not answer after `adb tcpip`; is the address the phone's?")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_devices_skips_network_and_unauthorized() {
        let text = "List of devices attached\n\
			MRPRQCV4BMNJ8XUS\tdevice\n\
			192.168.0.176:5555\tdevice\n\
			phone:5555\toffline\n\
			emulator-5554\tdevice\n\
			0123456789\tunauthorized\n\n";
        assert_eq!(usb_devices(text), ["MRPRQCV4BMNJ8XUS"]);
    }

    #[test]
    fn sensor_privacy_is_read_per_sensor() {
        let dump = |camera: u32| {
            format!(
                "SENSOR PRIVACY MANAGER STATE (dumpsys sensor_privacy)\n{{\n  users={{\n    user_id=0\n    sensors={{\n      \
				 sensor=1\n      toggles={{\n        toggle_type=1\n        state_type=2\n      }}\n      \
				 sensor=2\n      toggles={{\n        toggle_type=1\n        state_type={camera}\n      }}\n    }}\n  }}\n}}\n"
            )
        };
        assert_eq!(parse_sensor_blocked(&dump(1), 2), Some(true));
        assert_eq!(parse_sensor_blocked(&dump(1), 1), Some(false));
        assert_eq!(parse_sensor_blocked(&dump(2), 2), Some(false));
        assert_eq!(parse_sensor_blocked("error: closed", 2), None);
    }

    #[test]
    fn target_needs_an_address() {
        let mut device = Device::default();
        assert_eq!(target(&device), None);
        device.address = Some("phone".into());
        assert_eq!(target(&device).as_deref(), Some("phone:5555"));
    }
}
