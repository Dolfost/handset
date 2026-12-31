//! `handset daemon`: the socket, and a thread per client.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::hub::Hub;
use crate::proto::{Kind, Reply, Request};
use crate::{adb, config, scrcpy, stream};

pub fn run(config_path: Option<&Path>) -> Result<()> {
    let (config, path) = config::load(config_path)?;
    match &path {
        Some(path) => eprintln!("handset: config from {}", path.display()),
        None => eprintln!("handset: no config file, using the defaults (the phone on USB)"),
    }

    let socket = config::socket_path();
    if UnixStream::connect(&socket).is_ok() {
        bail!("a handset daemon already answers on {}", socket.display());
    }
    let _ = std::fs::remove_file(&socket);
    if let Some(dir) = socket.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let listener = UnixListener::bind(&socket).with_context(|| format!("cannot listen on {}", socket.display()))?;
    listener.set_nonblocking(true)?;

    let stop = Arc::new(AtomicBool::new(false));
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        signal_hook::flag::register(signal, stop.clone())?;
    }

    let hub = Arc::new(Hub::new(config, config::state_path()));
    let supervisors: Vec<_> = [Kind::Camera, Kind::Mic]
        .into_iter()
        .map(|kind| {
            let hub = hub.clone();
            std::thread::Builder::new().name(kind.to_string()).spawn(move || stream::supervise(hub, kind))
        })
        .collect::<std::io::Result<_>>()?;
    eprintln!("handset: listening on {}", socket.display());

    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((client, _)) => {
                let hub = hub.clone();
                std::thread::spawn(move || {
                    let _ = serve(&hub, client);
                });
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
            Err(error) => eprintln!("handset: accept: {error}"),
        }
    }

    eprintln!("handset: stopping");
    hub.shutdown();
    for supervisor in supervisors {
        let _ = supervisor.join();
    }
    let _ = std::fs::remove_file(&socket);
    Ok(())
}

fn send(client: &mut UnixStream, reply: &Reply) -> std::io::Result<()> {
    let mut line = serde_json::to_string(reply)?;
    line.push('\n');
    client.write_all(line.as_bytes())
}

fn serve(hub: &Hub, client: UnixStream) -> std::io::Result<()> {
    client.set_nonblocking(false)?;
    let mut writer = client.try_clone()?;
    for line in BufReader::new(client).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let request: Request = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(error) => {
                send(&mut writer, &Reply::error(format!("bad request: {error}")))?;
                continue;
            }
        };
        if matches!(request, Request::Subscribe) {
            // A reply now and one on every change, until the client goes.
            let (mut seen, status) = hub.status();
            send(&mut writer, &Reply { status: Some(status), ..Reply::default() })?;
            while let Some((version, status)) = hub.next_status(seen) {
                seen = version;
                send(&mut writer, &Reply { status: Some(status), ..Reply::default() })?;
            }
            return Ok(());
        }
        send(&mut writer, &answer(hub, request))?;
    }
    Ok(())
}

fn answer(hub: &Hub, request: Request) -> Reply {
    let done = |result: Result<()>| match result {
        Ok(()) => Reply { status: Some(hub.status().1), ..Reply::default() },
        Err(error) => Reply::error(format!("{error:#}")),
    };
    match request {
        Request::Status | Request::Subscribe => done(Ok(())),
        Request::Stream { stream, action } => {
            hub.act(stream, action);
            done(Ok(()))
        }
        Request::Set { options } => done(hub.set(&options)),
        Request::Reset { key } => done(hub.reset(key.as_deref())),
        Request::Cameras { refresh } => match cameras(hub, refresh) {
            Ok(cameras) => Reply { cameras: Some(cameras), status: Some(hub.status().1), ..Reply::default() },
            Err(error) => Reply::error(format!("{error:#}")),
        },
    }
}

/// The phone's cameras, asked for once and then remembered.
fn cameras(hub: &Hub, refresh: bool) -> Result<Vec<crate::proto::CameraInfo>> {
    if let (false, Some(cameras)) = (refresh, hub.cameras()) {
        return Ok(cameras);
    }
    let serial = adb::ensure(&hub.config().device, &|_| ())?;
    let cameras = scrcpy::cameras(&serial)?;
    hub.set_cameras(cameras.clone());
    Ok(cameras)
}
