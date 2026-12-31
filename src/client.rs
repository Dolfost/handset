//! Talking to the daemon.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;

use anyhow::{Context, Result, anyhow, bail};

use crate::config;
use crate::proto::{CameraInfo, Reply, Request, Status};

pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Client {
    pub fn connect() -> Result<Self> {
        let path = config::socket_path();
        let writer = UnixStream::connect(&path).map_err(|error| {
			anyhow!(
				"the handset daemon is not running ({}: {error})\nstart it with `systemctl --user start handset` or `handset daemon`",
				path.display()
			)
		})?;
        Ok(Self { reader: BufReader::new(writer.try_clone()?), writer })
    }

    pub fn send(&mut self, request: &Request) -> Result<()> {
        let mut line = serde_json::to_string(request)?;
        line.push('\n');
        self.writer.write_all(line.as_bytes()).context("the daemon hung up")
    }

    /// The next reply; an error if the daemon reported one or went away.
    pub fn receive(&mut self) -> Result<Reply> {
        let mut line = String::new();
        if self.reader.read_line(&mut line).context("the daemon hung up")? == 0 {
            bail!("the daemon hung up");
        }
        let reply: Reply = serde_json::from_str(&line).context("the daemon sent something unreadable")?;
        match reply.error {
            Some(error) => bail!(error),
            None => Ok(reply),
        }
    }

    pub fn request(&mut self, request: &Request) -> Result<Reply> {
        self.send(request)?;
        self.receive()
    }

    pub fn status(&mut self) -> Result<Status> {
        self.request(&Request::Status)?.status.context("the daemon sent no status")
    }

    pub fn cameras(&mut self, refresh: bool) -> Result<Vec<CameraInfo>> {
        self.request(&Request::Cameras { refresh })?.cameras.context("the daemon sent no cameras")
    }

    pub fn set(&mut self, options: &[(&str, &str)]) -> Result<()> {
        let options = options.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect();
        self.request(&Request::Set { options }).map(drop)
    }
}
