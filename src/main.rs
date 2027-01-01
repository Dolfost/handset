//! handset: an Android phone as a webcam and a microphone for Linux.
//!
//! `handset daemon` keeps scrcpy running for the camera and the microphone;
//! every other command asks the daemon over its socket.

mod adb;
mod audio;
mod client;
mod config;
mod daemon;
mod hub;
mod menu;
mod proto;
mod run;
mod scrcpy;
mod show;
mod stream;
mod v4l2;

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};

use client::Client;
use proto::{Action, Kind, Request};

#[derive(Parser)]
#[command(version, about, max_term_width = 100)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the daemon that keeps the streams going
    Daemon {
        /// Config file to read instead of ~/.config/handset/config.toml and /etc/handset/config.toml
        #[arg(long, value_name = "PATH", env = "HANDSET_CONFIG")]
        config: Option<PathBuf>,
    },
    /// Turn the camera on or off
    #[command(visible_alias = "cam")]
    Camera {
        #[arg(value_enum, default_value = "toggle")]
        action: Action,
    },
    /// Turn the microphone on or off
    Mic {
        #[arg(value_enum, default_value = "toggle")]
        action: Action,
    },
    /// Show what the streams are doing
    Status {
        /// Print the daemon's state as JSON
        #[arg(long)]
        json: bool,
        /// Keep printing, one JSON object per change
        #[arg(long, requires = "json")]
        follow: bool,
    },
    /// Change options: `handset set camera.zoom 2` or `handset set camera.zoom=2 camera.torch=on`
    Set {
        #[arg(required = true, value_name = "KEY VALUE | KEY=VALUE")]
        options: Vec<String>,
    },
    /// Show the options, or one of them
    Get { key: Option<String> },
    /// Put an option, or all of them, back to the config file's value
    Reset { key: Option<String> },
    /// List the phone's cameras
    Cameras {
        /// Also list the sizes each camera captures at
        #[arg(long)]
        sizes: bool,
        /// Ask the phone again instead of using the remembered list
        #[arg(long)]
        refresh: bool,
        #[arg(long)]
        json: bool,
    },
    /// Pick a stream or an option in a launcher (walker, fuzzel, rofi, ...)
    Menu,
    /// Open the phone's screen in a window, with the keyboard and the mouse working in it
    Screen {
        /// More arguments for scrcpy, such as --turn-screen-off or --new-display
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, value_name = "SCRCPY ARGS")]
        args: Vec<String>,
    },
    /// Follow a stream as a waybar custom module
    Waybar {
        #[arg(value_enum)]
        stream: Kind,
    },
}

fn pairs(options: &[String]) -> Result<Vec<(&str, &str)>> {
    if options.iter().all(|option| option.contains('=')) {
        return Ok(options.iter().filter_map(|option| option.split_once('=')).collect());
    }
    if options.len() == 2 && !options[0].contains('=') {
        return Ok(vec![(&options[0], &options[1])]);
    }
    bail!("give either one KEY VALUE or any number of KEY=VALUE")
}

/// Prints a line for the bar on every change, and while the daemon is away
/// says so and keeps looking for it.
fn waybar(kind: Kind) -> Result<()> {
    let print = |line: String| -> Result<()> {
        let mut out = std::io::stdout().lock();
        writeln!(out, "{line}")?;
        Ok(out.flush()?)
    };
    loop {
        if let Ok(mut client) = Client::connect()
            && client.send(&Request::Subscribe).is_ok()
        {
            while let Ok(reply) = client.receive() {
                print(show::waybar(kind, reply.status.as_ref()))?;
            }
        }
        print(show::waybar(kind, None))?;
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn main_inner() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Cmd::Daemon { config } => daemon::run(config.as_deref()),
        Cmd::Camera { action } => stream(Kind::Camera, action),
        Cmd::Mic { action } => stream(Kind::Mic, action),
        Cmd::Status { json, follow } => {
            let mut client = Client::connect()?;
            if !json {
                print!("{}", show::status(&client.status()?));
                return Ok(());
            }
            client.send(&if follow { Request::Subscribe } else { Request::Status })?;
            loop {
                let reply = client.receive()?;
                println!("{}", serde_json::to_string(&reply.status)?);
                if !follow {
                    return Ok(());
                }
            }
        }
        Cmd::Set { options } => Client::connect()?.set(&pairs(&options)?),
        Cmd::Get { key } => {
            let status = Client::connect()?.status()?;
            match key {
                Some(key) => match status.settings.get(&key) {
                    Some(value) => println!("{value}"),
                    None => bail!("unknown option `{key}`; `handset get` lists them"),
                },
                None => {
                    for option in &config::KEYS {
                        println!("{:<19} {:<18} {}", option.name, status.setting(option.name), option.about);
                    }
                }
            }
            Ok(())
        }
        Cmd::Reset { key } => Client::connect()?.request(&Request::Reset { key }).map(drop),
        Cmd::Cameras { sizes, refresh, json } => {
            let cameras = Client::connect()?.cameras(refresh)?;
            if json {
                println!("{}", serde_json::to_string(&cameras)?);
            } else {
                print!("{}", show::cameras(&cameras, sizes));
            }
            Ok(())
        }
        Cmd::Menu => menu::run(&mut Client::connect()?),
        Cmd::Screen { args } => screen(&args),
        Cmd::Waybar { stream } => waybar(stream),
    }
}

/// Replaces this process with a scrcpy that mirrors the phone. It needs no
/// daemon: the config file says which phone, and adb is brought up the same
/// way as for the streams.
fn screen(args: &[String]) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let explicit = std::env::var_os("HANDSET_CONFIG").filter(|path| !path.is_empty()).map(PathBuf::from);
    let (config, _) = config::load(explicit.as_deref())?;
    let serial = adb::ensure(&config.device, &|step| eprintln!("handset: {step}"))?;
    let error = std::process::Command::new(scrcpy::program())
        .arg(format!("--serial={serial}"))
        .args(&config.screen.extra_args)
        .args(args)
        .exec();
    Err(anyhow::Error::new(error).context(format!("cannot run {}", scrcpy::program())))
}

fn stream(kind: Kind, action: Action) -> Result<()> {
    Client::connect()?.request(&Request::Stream { stream: kind, action }).map(drop)
}

fn main() -> ExitCode {
    match main_inner() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("handset: {error:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_takes_a_pair_or_assignments() {
        let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        assert_eq!(pairs(&args(&["camera.zoom", "2"])).unwrap(), [("camera.zoom", "2")]);
        assert_eq!(
            pairs(&args(&["camera.zoom=2", "camera.torch=on"])).unwrap(),
            [("camera.zoom", "2"), ("camera.torch", "on")]
        );
        assert!(pairs(&args(&["camera.zoom"])).is_err());
        assert!(pairs(&args(&["camera.zoom", "2", "camera.torch"])).is_err());
    }

    #[test]
    fn cli_is_consistent() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }
}
