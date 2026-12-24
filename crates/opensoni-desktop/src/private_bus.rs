//! A D-Bus session bus of its own for each test, so tests never touch the user's.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use crate::store::tests::TempDir;

pub struct PrivateBus {
    daemon: Child,
    address: String,
    pub dir: TempDir,
}

impl PrivateBus {
    /// `None` when `dbus-daemon` isn't installed.
    pub fn start(name: &str) -> Option<Self> {
        let dir = TempDir::new(name);
        let config = dir.0.join("bus.conf");
        // Without service files, so nothing gets started on demand.
        let text = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={}/bus</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>"#,
            dir.0.display()
        );
        std::fs::write(&config, text).unwrap();
        let started = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn();
        let Ok(mut daemon) = started else {
            eprintln!("skipped: dbus-daemon isn't installed");
            return None;
        };
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        Some(Self {
            daemon,
            address: address.trim().to_owned(),
            dir,
        })
    }

    pub async fn connect(&self) -> zbus::Connection {
        self.connect_with_timeout(Duration::from_secs(5)).await
    }

    /// `limit` is how long a call may take on this connection.
    pub async fn connect_with_timeout(&self, limit: Duration) -> zbus::Connection {
        let address = zbus::connection::Builder::address(self.address.as_str());
        let connecting = crate::bus::build(address, limit);
        tokio::time::timeout(Duration::from_secs(5), connecting)
            .await
            .expect("the private bus doesn't answer")
            .unwrap()
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}
