//! Linux backend: BlueZ over D-Bus, through `bluer`.
//!
//! Connecting goes through a registered RFCOMM *client profile* for the
//! device's service UUID. BlueZ then finds the RFCOMM channel through SDP and
//! hands us a connected socket. No raw SDP code needed.

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use bluer::rfcomm::{Profile, ProfileHandle, Role, Stream};
use bluer::{Address, Session};
use futures_util::StreamExt;
use opensoni_proto::ProtocolVersion;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::{DeviceInfo, TransportError};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

impl From<bluer::Error> for TransportError {
    fn from(e: bluer::Error) -> Self {
        Self::Backend(e.to_string())
    }
}

pub async fn list_devices() -> Result<Vec<DeviceInfo>, TransportError> {
    let session = Session::new().await?;
    let adapter = session.default_adapter().await?;

    let mut out = Vec::new();
    for address in adapter.device_addresses().await? {
        let device = adapter.device(address)?;
        if !device.is_paired().await? {
            continue;
        }
        let uuids = device.uuids().await?.unwrap_or_default();
        let Some(version) = ProtocolVersion::from_service_uuids(&uuids) else {
            continue;
        };
        out.push(DeviceInfo {
            address: address.to_string(),
            name: device.alias().await?,
            version,
            connected: device.is_connected().await?,
        });
    }
    out.sort_by(|a, b| b.connected.cmp(&a.connected).then(a.name.cmp(&b.name)));
    Ok(out)
}

/// An open RFCOMM link. Keeps the BlueZ session and profile registration
/// alive for as long as the link exists.
pub struct BluezLink {
    stream: Stream,
    _profile: ProfileHandle,
    _session: Session,
}

pub async fn connect(address: &str, version: ProtocolVersion) -> Result<BluezLink, TransportError> {
    let addr: Address = address
        .parse()
        .map_err(|_| TransportError::DeviceNotFound(address.to_owned()))?;

    let session = Session::new().await?;
    let adapter = session.default_adapter().await?;
    let device = adapter.device(addr)?;
    if !device.is_paired().await? {
        return Err(TransportError::DeviceNotFound(address.to_owned()));
    }

    let uuid = version.service_uuid();
    let mut profile = session
        .register_profile(Profile {
            uuid,
            name: Some("OpenSoni".into()),
            role: Some(Role::Client),
            require_authentication: Some(false),
            require_authorization: Some(false),
            auto_connect: Some(false),
            ..Default::default()
        })
        .await?;

    // connect_profile only returns once we accept, so run it in the background.
    let connect = tokio::spawn(async move { device.connect_profile(&uuid).await });

    let request = loop {
        let next = tokio::time::timeout(CONNECT_TIMEOUT, profile.next())
            .await
            .map_err(|_| TransportError::Timeout)?;
        match next {
            Some(req) if req.device() == addr => break req,
            Some(req) => {
                tracing::debug!(other = %req.device(), "ignoring connection from another device");
                req.reject(bluer::rfcomm::ReqError::Rejected);
            }
            None => {
                return Err(TransportError::Backend(
                    "profile registration closed".into(),
                ));
            }
        }
    };

    let stream = request.accept()?;
    match connect.await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!(error = %e, "connect_profile reported an error after accept"),
        Err(e) => tracing::warn!(error = %e, "connect_profile task failed"),
    }

    tracing::info!(%addr, ?version, "RFCOMM link open");
    Ok(BluezLink {
        stream,
        _profile: profile,
        _session: session,
    })
}

impl AsyncRead for BluezLink {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for BluezLink {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
