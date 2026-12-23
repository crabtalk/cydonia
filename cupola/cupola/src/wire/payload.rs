//! The encoding of every payload an envelope carries: a service's requests,
//! responses and events, and a [`Fault`](crate::wire::Fault). MessagePack,
//! structs as maps keyed by field name.

use crate::Error;
use serde::{Serialize, de::DeserializeOwned};

pub fn encode<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, Error> {
    rmp_serde::to_vec_named(value).map_err(Error::EncodePayload)
}

pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    rmp_serde::from_slice(bytes).map_err(Error::DecodePayload)
}
