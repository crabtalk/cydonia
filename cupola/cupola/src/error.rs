/// What a Cupola call fails with.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("encode: {0}")]
    Encode(postcard::Error),
    #[error("decode: {0}")]
    Decode(postcard::Error),
    #[error("encode payload: {0}")]
    EncodePayload(rmp_serde::encode::Error),
    #[error("decode payload: {0}")]
    DecodePayload(rmp_serde::decode::Error),
    #[error("frame of {0} bytes is over the limit")]
    Oversized(usize),
    /// The other side has no handler registered under this name.
    #[error("no service named {0}")]
    NoService(String),
    /// The other side's handler, or its decoding of the request, failed.
    #[error("{service}: {message}")]
    Remote { service: String, message: String },
    /// The client or server this call went through was dropped, or the
    /// client was closed.
    #[error("closed")]
    Closed,
    /// The other side was made with another protocol version. Nothing it
    /// sent over the connection was decoded.
    #[error("protocol version {theirs} on the other side, {ours} on this one")]
    Version { ours: u32, theirs: u32 },
    /// The other side answered a request of a service's operation with the
    /// response of another.
    #[error("{0} answered another operation")]
    Mismatched(String),
    /// The connection a request was sent over alone ended before it was
    /// answered.
    #[error("the connection the request was sent over has ended")]
    Detached,
    /// The server was started afresh before it answered; the request may or
    /// may not have run on the one before.
    #[error("the server was restarted")]
    Restarted,
}
