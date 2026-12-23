//! The byte stream: each side's [`Hello`] first, then frames, each a
//! little-endian `u32` length and a postcard-encoded [`Envelope`] of that
//! many bytes.

use std::io;

use futures::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use serde::{Deserialize, Serialize};

use crate::Error;

pub mod bytes;
pub mod payload;

/// The largest encoded envelope [`Envelope::read`] accepts.
pub const MAX_FRAME: u32 = 64 << 20;

/// The most an envelope's encoding adds to its service name and payload:
/// postcard varints of at most 10 bytes for the id, `ack_id`, a response's
/// `to` and the two lengths, and 5 for the kind's tag.
const OVERHEAD: usize = 5 * 10 + 5;

/// What each side writes first on a connection: the embedder's protocol
/// version, a little-endian `u32`, then the side's instance, a little-endian
/// `u64` drawn when the side is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hello {
    pub version: u32,
    pub instance: u64,
}

/// One message between a client and a server, either way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    /// 0 on an [`Kind::Ack`]. Otherwise unique per sender, increasing from 1
    /// in the order envelopes are written.
    pub id: u64,
    /// The highest id the sender has received from the peer, 0 for none.
    pub ack_id: u64,
    /// The [`Service::NAME`](crate::Service::NAME) the payload belongs to,
    /// empty on an [`Kind::Ack`].
    pub service: String,
    pub kind: Kind,
    pub payload: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// Carries only `ack_id`; never kept for resending.
    Ack,
    Request,
    /// The answer to the request whose id is `to`.
    Response {
        to: u64,
    },
    /// The request whose id is `to` got no response; the payload is a
    /// [`Fault`].
    Failure {
        to: u64,
    },
    /// Pushed unasked.
    Event,
}

/// The payload of a [`Kind::Failure`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fault {
    NoService,
    Failed(String),
}

impl Envelope {
    /// Refuses a service name and payload whose envelope could encode over
    /// [`MAX_FRAME`].
    pub fn fits(service: &str, payload: &[u8]) -> Result<(), Error> {
        let bound = service.len() + payload.len() + OVERHEAD;
        if bound > MAX_FRAME as usize {
            return Err(Error::Oversized(bound));
        }
        Ok(())
    }

    pub fn ack() -> Self {
        Self {
            id: 0,
            ack_id: 0,
            service: String::new(),
            kind: Kind::Ack,
            payload: Vec::new(),
        }
    }

    /// The next envelope on the stream, or `None` when the stream ends
    /// between frames.
    pub async fn read(reader: &mut (impl AsyncRead + Unpin)) -> Result<Option<Self>, Error> {
        let Some(len) = read_u32(reader).await? else {
            return Ok(None);
        };
        if len > MAX_FRAME {
            return Err(Error::Oversized(len as usize));
        }
        let mut body = vec![0; len as usize];
        reader.read_exact(&mut body).await?;
        postcard::from_bytes(&body).map(Some).map_err(Error::Decode)
    }

    /// Writes one frame and flushes.
    pub async fn write(&self, writer: &mut (impl AsyncWrite + Unpin)) -> Result<(), Error> {
        let body = postcard::to_allocvec(self).map_err(Error::Encode)?;
        let len = match u32::try_from(body.len()) {
            Ok(len) if len <= MAX_FRAME => len,
            _ => return Err(Error::Oversized(body.len())),
        };
        writer.write_all(&len.to_le_bytes()).await?;
        writer.write_all(&body).await?;
        writer.flush().await?;
        Ok(())
    }
}

impl Hello {
    /// The other side's hello, or `None` when the stream ends before it. A
    /// side of a version other than `ours` fails with [`Error::Version`],
    /// read no further than its version.
    pub async fn read(
        reader: &mut (impl AsyncRead + Unpin),
        ours: u32,
    ) -> Result<Option<Self>, Error> {
        let Some(version) = read_u32(reader).await? else {
            return Ok(None);
        };
        if version != ours {
            return Err(Error::Version {
                ours,
                theirs: version,
            });
        }
        let mut instance = [0; 8];
        reader.read_exact(&mut instance).await?;
        Ok(Some(Self {
            version,
            instance: u64::from_le_bytes(instance),
        }))
    }

    /// Writes the hello and flushes.
    pub async fn write(self, writer: &mut (impl AsyncWrite + Unpin)) -> Result<(), Error> {
        writer.write_all(&self.version.to_le_bytes()).await?;
        writer.write_all(&self.instance.to_le_bytes()).await?;
        writer.flush().await?;
        Ok(())
    }
}

/// A little-endian `u32`, or `None` when the stream ends before its first
/// byte.
async fn read_u32(reader: &mut (impl AsyncRead + Unpin)) -> Result<Option<u32>, Error> {
    let mut bytes = [0; 4];
    let mut filled = 0;
    while filled < bytes.len() {
        match reader.read(&mut bytes[filled..]).await? {
            0 if filled == 0 => return Ok(None),
            0 => return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into()),
            n => filled += n,
        }
    }
    Ok(Some(u32::from_le_bytes(bytes)))
}
