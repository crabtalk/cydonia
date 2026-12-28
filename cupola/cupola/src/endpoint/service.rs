use serde::{Serialize, de::DeserializeOwned};

/// A protocol extension: the name envelopes are routed by, and the types its
/// payloads decode to.
///
/// The side that answers a service and the side that calls it agree on it
/// only by `NAME` and by the encoding of these types; both sides must build
/// from one definition.
pub trait Service: 'static {
    /// Unique among the services one side registers.
    const NAME: &'static str;
    /// What the calling side asks.
    type Request: Serialize + DeserializeOwned + Send + 'static;
    /// What the answering side answers one request with.
    type Response: Serialize + DeserializeOwned + Send + 'static;
    /// What is pushed unasked.
    type Event: Serialize + DeserializeOwned + Send + 'static;
}

/// Defines a [`Service`] once, for the side that answers it and the side that
/// calls it.
///
/// ```ignore
/// cupola::service! {
///     /// Repeats what it is told.
///     pub service echo {
///         const NAME = "echo";
///         type Event = Said;
///         type Snapshot = Vec<String>;
///         /// Says `text`, answering how many things have been said.
///         fn say(text: String) -> usize;
///         fn clear();
///     }
/// }
/// ```
///
/// expands to a module `echo` holding:
///
/// - `Service`, the unit struct implementing [`Service`] with `NAME`.
/// - `Event` and `Snapshot`, aliases of the declared types.
/// - `Request`, an enum with a variant per operation named as the operation,
///   its arguments as fields (`Request::say { text }`), and `Snapshot`. An
///   attribute on an argument is on its field.
/// - `Response`, an enum with a variant per operation named as the operation,
///   holding its output (`()` without `->`), and `Snapshot(Snapshot)`.
/// - `Handler`, a trait with `fn say(&mut self, text: String) -> usize` per
///   operation and `fn snapshot(&mut self) -> Snapshot`.
/// - `dispatch(handler: &mut impl Handler, request: Request) -> Response`.
/// - `answer(handler: impl Handler + Send + 'static)`, the handler
///   [`Server::register`](crate::Server::register) and
///   [`Client::register`](crate::Client::register) take for `echo::Service`.
///   It runs `dispatch` on the connection's receive path, one request at a
///   time, in the order requests arrive.
/// - `Client`, the typed caller: `From<Handle<Service>>`, `Deref` to that
///   [`Handle`](crate::Handle), and
///   `async fn say(&self, text: String) -> Result<usize, Error>` per
///   operation, `async fn snapshot(&self) -> Result<Snapshot, Error>`, and
///   `async fn follow(&self) -> Result<(Snapshot, Events<Service>), Error>`:
///   the snapshot, and the events pushed after it
///   ([`Handle::follow`](crate::Handle::follow)).
///
/// Events are pushed with the side's
/// [`Emitter<echo::Service>`](crate::Emitter), which the handler holds.
///
/// Items of the module the macro is invoked in are in scope inside `echo`.
/// The invoking crate depends on `serde` with its `derive` feature. No
/// operation is named `snapshot` or `follow`.
#[macro_export]
macro_rules! service {
    (@output) => { () };
    (@output $output:ty) => { $output };
    (
        $(#[$meta:meta])*
        $vis:vis service $name:ident {
            const NAME = $wire:literal;
            type Event = $event:ty;
            type Snapshot = $snapshot:ty;
            $(
                $(#[$op_meta:meta])*
                fn $op:ident(
                    $($(#[$arg_meta:meta])* $arg:ident: $arg_ty:ty),* $(,)?
                ) $(-> $output:ty)?;
            )*
        }
    ) => {
        $(#[$meta])*
        $vis mod $name {
            #[allow(unused_imports)]
            use super::*;

            pub type Event = $event;

            pub type Snapshot = $snapshot;

            pub struct Service;

            impl $crate::Service for Service {
                const NAME: &'static str = $wire;
                type Request = Request;
                type Response = Response;
                type Event = Event;
            }

            #[allow(non_camel_case_types)]
            #[derive(::serde::Serialize, ::serde::Deserialize)]
            pub enum Request {
                $(
                    $(#[$op_meta])*
                    $op { $($(#[$arg_meta])* $arg: $arg_ty),* },
                )*
                Snapshot,
            }

            #[allow(non_camel_case_types)]
            #[derive(::serde::Serialize, ::serde::Deserialize)]
            pub enum Response {
                $(
                    $(#[$op_meta])*
                    $op($crate::service!(@output $($output)?)),
                )*
                Snapshot(Snapshot),
            }

            pub trait Handler {
                $(
                    $(#[$op_meta])*
                    fn $op(&mut self, $($arg: $arg_ty),*) -> $crate::service!(@output $($output)?);
                )*

                fn snapshot(&mut self) -> Snapshot;
            }

            pub fn dispatch(handler: &mut impl Handler, request: Request) -> Response {
                match request {
                    $(Request::$op { $($arg),* } => Response::$op(handler.$op($($arg),*)),)*
                    Request::Snapshot => Response::Snapshot(handler.snapshot()),
                }
            }

            pub fn answer(
                handler: impl Handler + Send + 'static,
            ) -> impl Fn(Request) -> ::std::future::Ready<$crate::__Result<Response>>
            + Send
            + Sync
            + 'static {
                let handler = ::std::sync::Mutex::new(handler);
                move |request| {
                    let mut handler = handler
                        .lock()
                        .unwrap_or_else(::std::sync::PoisonError::into_inner);
                    ::std::future::ready(Ok(dispatch(&mut *handler, request)))
                }
            }

            #[derive(Clone)]
            pub struct Client {
                handle: $crate::Handle<Service>,
            }

            impl From<$crate::Handle<Service>> for Client {
                fn from(handle: $crate::Handle<Service>) -> Self {
                    Self { handle }
                }
            }

            impl ::std::ops::Deref for Client {
                type Target = $crate::Handle<Service>;

                fn deref(&self) -> &Self::Target {
                    &self.handle
                }
            }

            #[allow(unreachable_patterns)]
            impl Client {
                $(
                    $(#[$op_meta])*
                    pub async fn $op(
                        &self,
                        $($arg: $arg_ty),*
                    ) -> ::std::result::Result<$crate::service!(@output $($output)?), $crate::Error> {
                        match self.handle.request(&Request::$op { $($arg),* }).await? {
                            Response::$op(output) => Ok(output),
                            _ => Err($crate::Error::Mismatched($wire.to_owned())),
                        }
                    }
                )*

                pub async fn snapshot(&self) -> ::std::result::Result<Snapshot, $crate::Error> {
                    match self.handle.request(&Request::Snapshot).await? {
                        Response::Snapshot(snapshot) => Ok(snapshot),
                        _ => Err($crate::Error::Mismatched($wire.to_owned())),
                    }
                }

                pub async fn follow(
                    &self,
                ) -> ::std::result::Result<(Snapshot, $crate::Events<Service>), $crate::Error> {
                    match self.handle.follow(&Request::Snapshot).await? {
                        (Response::Snapshot(snapshot), events) => Ok((snapshot, events)),
                        _ => Err($crate::Error::Mismatched($wire.to_owned())),
                    }
                }
            }
        }
    };
}
