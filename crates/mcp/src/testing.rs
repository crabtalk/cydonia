//! Checks on a tool call's [`Outcome`], for tests of the tools and of the
//! runtime that answers them.

use crate::tool::{Outcome, Trouble};
use serde_json::Value;

/// What a call that worked said.
pub fn said(outcome: Outcome) -> String {
    match outcome {
        Ok(answer) => answer.text,
        Err(Trouble::Refused(why)) => panic!("refused: {why}"),
        Err(Trouble::Invalid(why)) => panic!("invalid: {why}"),
    }
}

/// What a call that was told no said.
pub fn refused(outcome: Outcome) -> String {
    match outcome {
        Err(Trouble::Refused(why)) => why,
        Err(Trouble::Invalid(why)) => panic!("invalid, not refused: {why}"),
        Ok(answer) => panic!("it worked: {}", answer.text),
    }
}

/// What a call answered beside its words: the `data` a tool puts structured
/// results in.
pub fn structured(outcome: Outcome) -> Value {
    match outcome {
        Ok(answer) => answer.data.expect("the call answered with data"),
        Err(Trouble::Refused(why)) => panic!("refused: {why}"),
        Err(Trouble::Invalid(why)) => panic!("invalid: {why}"),
    }
}

/// What a call whose arguments were not understood said.
pub fn invalid(outcome: Outcome) -> String {
    match outcome {
        Err(Trouble::Invalid(why)) => why,
        Err(Trouble::Refused(why)) => panic!("refused, not invalid: {why}"),
        Ok(answer) => panic!("it worked: {}", answer.text),
    }
}
