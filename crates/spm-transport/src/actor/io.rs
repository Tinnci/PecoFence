//! Framing, reader lifecycle, jitter, and native pipe probe.
#[cfg(windows)]
use std::collections::BTreeSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use spm_contracts::Envelope;
#[cfg(windows)]
use spm_contracts::{
    Body, Direction, Feature, HelloRequest, PROTOCOL_MAJOR, PROTOCOL_MINOR, Request, RequestId,
    Response,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn jitter(base: Duration) -> Duration {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    let percent = 80 + (nanos % 41) as u64;
    base.mul_f64(percent as f64 / 100.0)
}

pub(super) fn spawn_reader<R: AsyncRead + Unpin + Send + 'static>(
    mut reader: R,
    tx: mpsc::Sender<Envelope>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            match read_envelope(&mut reader).await {
                Ok(envelope) => {
                    if tx.send(envelope).await.is_err() {
                        break;
                    }
                }
                Err(error) => {
                    if error.kind() != std::io::ErrorKind::UnexpectedEof {
                        tracing::warn!(kind = ?error.kind(), %error, "transport.read_failed");
                    } else {
                        tracing::debug!("transport.reader_eof");
                    }
                    break;
                }
            }
        }
    })
}

pub(super) async fn reap_reader(handle: JoinHandle<()>, timeout: Duration) -> bool {
    handle.abort();
    match tokio::time::timeout(timeout, handle).await {
        Ok(_) => true,
        Err(_) => {
            tracing::error!("transport.reader_reap_timeout");
            false
        }
    }
}

pub(super) async fn read_envelope(
    reader: &mut (impl AsyncRead + Unpin),
) -> std::io::Result<Envelope> {
    let mut prefix = [0u8; 4];
    reader.read_exact(&mut prefix).await?;
    let size = spm_contracts::validate_declared_length(prefix)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let mut frame = Vec::with_capacity(size + 4);
    frame.extend_from_slice(&prefix);
    frame.resize(size + 4, 0);
    reader.read_exact(&mut frame[4..]).await?;
    spm_contracts::decode_frame(&frame)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
}

pub(super) async fn write_envelope(
    writer: &mut (impl AsyncWrite + Unpin),
    envelope: &Envelope,
) -> std::io::Result<()> {
    let frame = spm_contracts::encode_frame(envelope)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    tokio::time::timeout(Duration::from_secs(10), async {
        writer.write_all(&frame).await?;
        writer.flush().await
    })
    .await
    .map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "SPM write timed out; remote outcome unknown",
        )
    })?
}

/// A candidate binary can verify its own pinned SPM contract before replacing the desktop UI.
#[cfg(windows)]
pub async fn probe(identity: &spm_contracts::EndpointIdentity) -> std::io::Result<()> {
    let endpoint = spm_contracts::v2_pipe_name(identity)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?;
    tokio::time::timeout(Duration::from_secs(3), async {
        let mut pipe = tokio::net::windows::named_pipe::ClientOptions::new().open(&endpoint)?;
        let request_id = RequestId::new();
        let required = BTreeSet::from([
            Feature::Multiplexing,
            Feature::Pagination,
            Feature::Navigation,
            Feature::Briefing,
        ]);
        write_envelope(
            &mut pipe,
            &Envelope {
                protocol_major: PROTOCOL_MAJOR,
                protocol_minor: PROTOCOL_MINOR,
                daemon_session: None,
                request_id: Some(request_id),
                subscription_id: None,
                revision: None,
                body: Body::Request(Request::Hello(HelloRequest {
                    client_build: env!("CARGO_PKG_VERSION").into(),
                    protocol_major: PROTOCOL_MAJOR,
                    protocol_minor: PROTOCOL_MINOR,
                    features: required.clone(),
                })),
            },
        )
        .await?;
        let reply = read_envelope(&mut pipe).await?;
        reply
            .validate(Direction::ServerToClient)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        if reply.request_id != Some(request_id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "SPM probe request id mismatch",
            ));
        }
        match reply.body {
            Body::Response(Response::Hello(hello)) if required.is_subset(&hello.features) => Ok(()),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "SPM daemon rejected the PecoFence contract or required features",
            )),
        }
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "SPM probe timed out"))?
}
