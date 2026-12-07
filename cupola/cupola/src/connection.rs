use std::{convert::Infallible, future::Future, pin::Pin};

use futures::{AsyncRead, AsyncWrite, FutureExt as _, channel::oneshot, future::Shared};

/// One transport's pair of byte streams between a client and a server.
///
/// A reader at end of stream ends the attachment it was handed to.
pub struct Connection {
    pub(crate) reader: Pin<Box<dyn AsyncRead + Send>>,
    pub(crate) writer: Pin<Box<dyn AsyncWrite + Send>>,
}

/// The attachment of one [`Connection`] a request arrived over, as a handler
/// registered with [`Server::register_attached`](crate::Server::register_attached)
/// is handed it.
#[derive(Clone)]
pub struct Attachment {
    ended: Shared<oneshot::Receiver<Infallible>>,
    /// The peer's count of attachments when this one began.
    pub(crate) generation: u64,
}

impl Connection {
    pub fn new(
        reader: impl AsyncRead + Send + 'static,
        writer: impl AsyncWrite + Send + 'static,
    ) -> Self {
        Self {
            reader: Box::pin(reader),
            writer: Box::pin(writer),
        }
    }
}

impl Attachment {
    /// An attachment that lasts while the sender is held.
    pub(crate) fn start(generation: u64) -> (oneshot::Sender<Infallible>, Self) {
        let (live, ended) = oneshot::channel();
        (
            live,
            Self {
                ended: ended.shared(),
                generation,
            },
        )
    }

    /// Resolves once the attachment has ended, at once where it already has.
    /// A later attachment of another connection, to the same side, is
    /// another [`Attachment`].
    pub fn ended(&self) -> impl Future<Output = ()> + Send + use<> {
        self.ended.clone().map(drop)
    }
}
