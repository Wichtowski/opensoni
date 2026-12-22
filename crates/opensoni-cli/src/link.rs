//! How a subcommand reaches the headphones: through the running app when there
//! is one, otherwise with a short session of its own.
//!
//! Only one process can hold the headphones' control channel. When the app is
//! running it owns it, so the CLI sends typed commands over the app's socket
//! instead of failing with "UUID already registered".

use anyhow::{Context, Result, bail};
use opensoni_ipc::status::{Connection, DeviceStatus};
use opensoni_ipc::{Command, Outcome, Status};

pub enum Link {
    #[cfg(unix)]
    App {
        client: opensoni_ipc::unix::Client,
        /// The `--device` the user asked for, if any.
        address: Option<String>,
    },
    #[cfg(all(target_os = "linux", feature = "bluez"))]
    Direct(Direct),
    /// Keeps the type inhabited-looking on systems with neither way in; never built.
    #[cfg(not(unix))]
    #[allow(dead_code)]
    Never(std::convert::Infallible),
}

#[cfg(all(target_os = "linux", feature = "bluez"))]
pub struct Direct {
    pub info: opensoni_transport::DeviceInfo,
    pub device: opensoni_core::Device<opensoni_transport::linux::BluezLink>,
}

impl Link {
    /// Through the app if it runs, else connects to `address` or the first connected headphones.
    pub async fn open(address: Option<String>) -> Result<Self> {
        #[cfg(unix)]
        if let Some(client) = opensoni_ipc::unix::Client::connect_default()
            .await
            .context("could not reach the OpenSoni app")?
        {
            tracing::info!("using the running OpenSoni app");
            return Ok(Self::App { client, address });
        }
        #[cfg(all(target_os = "linux", feature = "bluez"))]
        {
            let info = crate::find_device(address).await?;
            let link = opensoni_transport::linux::connect(&info.address, info.version).await?;
            let device = opensoni_core::Device::new(link, info.version);
            Ok(Self::Direct(Direct { info, device }))
        }
        #[cfg(not(all(target_os = "linux", feature = "bluez")))]
        {
            let _ = address;
            bail!("talking to real headphones only works on Linux for now")
        }
    }

    /// The whole status, also when no headphones are connected.
    pub async fn status(&mut self) -> Result<Status> {
        match self {
            #[cfg(unix)]
            Self::App { client, .. } => Ok(client.status().await?),
            #[cfg(all(target_os = "linux", feature = "bluez"))]
            Self::Direct(direct) => {
                let state = direct.device.initialize().await?;
                Ok(Status::connected(&direct.info, &state))
            }
            #[cfg(not(unix))]
            Self::Never(never) => match *never {},
        }
    }

    /// The connected headphones, or an error saying why there are none.
    pub async fn device(&mut self) -> Result<DeviceStatus> {
        let status = self.status().await?;
        let wanted = self.address().map(str::to_owned);
        connected(status, wanted.as_deref())
    }

    fn address(&self) -> Option<&str> {
        match self {
            #[cfg(unix)]
            Self::App { address, .. } => address.as_deref(),
            #[cfg(all(target_os = "linux", feature = "bluez"))]
            Self::Direct(_) => None,
            #[cfg(not(unix))]
            Self::Never(never) => match *never {},
        }
    }

    pub async fn run(&mut self, command: Command) -> Result<Outcome> {
        match self {
            #[cfg(unix)]
            Self::App { client, address } => Ok(client.command(address.clone(), command).await?),
            #[cfg(all(target_os = "linux", feature = "bluez"))]
            Self::Direct(direct) => Ok(opensoni_ipc::apply(&direct.device, command).await?),
            #[cfg(not(unix))]
            Self::Never(never) => match *never {},
        }
    }

    /// Statuses as they change, starting with the current one.
    pub async fn watch(self) -> Result<Updates> {
        match self {
            #[cfg(unix)]
            Self::App { client, .. } => Ok(Updates::App(client.watch().await?)),
            #[cfg(all(target_os = "linux", feature = "bluez"))]
            Self::Direct(direct) => {
                direct.device.initialize().await?;
                let states = direct.device.state();
                Ok(Updates::Direct {
                    direct: Box::new(direct),
                    states,
                    first: true,
                    done: false,
                })
            }
            #[cfg(not(unix))]
            Self::Never(never) => match never {},
        }
    }

    /// Answers a question the headphones raised after a write, then reports the result.
    pub async fn finish(&mut self, outcome: Outcome) -> Result<()> {
        if let Outcome::NeedsAnswer { alert } = outcome {
            println!("{alert}");
            let positive = confirm("Continue?")?;
            self.run(Command::AnswerAlert { positive }).await?;
            if !positive {
                println!("Cancelled");
                return Ok(());
            }
        }
        println!("Done");
        Ok(())
    }
}

/// The device in `status`, if it is connected and is the one asked for.
pub fn connected(status: Status, wanted: Option<&str>) -> Result<DeviceStatus> {
    let message = status.message.clone();
    let device = match (status.state, status.device) {
        (Connection::Connected, Some(device)) => device,
        (Connection::Connecting, Some(device)) => {
            bail!("{} is still connecting; try again in a moment", device.name)
        }
        _ => bail!(
            "no connected Sony headphones{}",
            message.map_or(String::new(), |message| format!(": {message}"))
        ),
    };
    if let Some(wanted) = wanted
        && !device.address.eq_ignore_ascii_case(wanted)
    {
        bail!(
            "the OpenSoni app is connected to {} ({}), not {wanted}",
            device.name,
            device.address
        );
    }
    Ok(device)
}

pub enum Updates {
    #[cfg(unix)]
    App(opensoni_ipc::unix::Watch),
    #[cfg(not(unix))]
    #[allow(dead_code)]
    Never(std::convert::Infallible),
    #[cfg(all(target_os = "linux", feature = "bluez"))]
    Direct {
        direct: Box<Direct>,
        states: tokio::sync::watch::Receiver<opensoni_core::DeviceState>,
        first: bool,
        done: bool,
    },
}

impl Updates {
    /// The next status, or `None` when there will be no more.
    pub async fn next(&mut self) -> Result<Option<Status>> {
        match self {
            #[cfg(unix)]
            Self::App(watch) => Ok(watch.next().await?),
            #[cfg(all(target_os = "linux", feature = "bluez"))]
            Self::Direct {
                direct,
                states,
                first,
                done,
            } => {
                if *done {
                    return Ok(None);
                }
                if !std::mem::take(first) && states.changed().await.is_err() {
                    *done = true;
                    return Ok(Some(Status::searching("Headphones disconnected")));
                }
                let state = states.borrow_and_update().clone();
                if !state.connected {
                    *done = true;
                    return Ok(Some(Status::searching("Headphones disconnected")));
                }
                Ok(Some(Status::connected(&direct.info, &state)))
            }
            #[cfg(not(unix))]
            Self::Never(never) => match *never {},
        }
    }
}

/// Asks on the terminal. Anything but "y" or "yes", or no terminal, means no.
fn confirm(question: &str) -> Result<bool> {
    use std::io::{IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        println!("{question} No (not a terminal)");
        return Ok(false);
    }
    print!("{question} [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}
