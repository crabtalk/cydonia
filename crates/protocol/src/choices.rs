//! What a session asks its agent for — its mode and config options — and what
//! the agent offers.

use cydonia_acp_proto::{
    SessionConfigKind, SessionConfigOption, SessionConfigOptionValue, SessionConfigSelectOption,
    SessionConfigSelectOptions, SessionModeState,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub mode: Option<String>,
    pub config: BTreeMap<String, SessionConfigOptionValue>,
}

impl Choices {
    pub fn capture(modes: Option<&SessionModeState>, config: &[SessionConfigOption]) -> Self {
        Self {
            mode: modes.map(|modes| modes.current_mode_id.to_string()),
            config: config
                .iter()
                .map(|option| (option.id.to_string(), current(option)))
                .collect(),
        }
    }
}

pub fn current(option: &SessionConfigOption) -> SessionConfigOptionValue {
    match &option.kind {
        SessionConfigKind::Select(select) => SessionConfigOptionValue::ValueId {
            value: select.current_value.clone(),
        },
        SessionConfigKind::Boolean(flag) => SessionConfigOptionValue::Boolean {
            value: flag.current_value,
        },
    }
}

/// Put `value` on `option` as its current value. Callers check
/// [`supports`] first; a value of the other shape is left out.
pub fn adopt(option: &mut SessionConfigOption, value: SessionConfigOptionValue) {
    match (&mut option.kind, value) {
        (SessionConfigKind::Select(select), SessionConfigOptionValue::ValueId { value }) => {
            select.current_value = value;
        }
        (SessionConfigKind::Boolean(flag), SessionConfigOptionValue::Boolean { value }) => {
            flag.current_value = value;
        }
        _ => {}
    }
}

/// A select's values, with a group's rows folded in beside the ungrouped ones.
pub fn select_values(options: &SessionConfigSelectOptions) -> Vec<&SessionConfigSelectOption> {
    match options {
        SessionConfigSelectOptions::Ungrouped(options) => options.iter().collect(),
        SessionConfigSelectOptions::Grouped(groups) => groups
            .iter()
            .flat_map(|group| group.options.iter())
            .collect(),
    }
}

pub fn supports(option: &SessionConfigOption, value: &SessionConfigOptionValue) -> bool {
    match (&option.kind, value) {
        (SessionConfigKind::Boolean(_), SessionConfigOptionValue::Boolean { .. }) => true,
        (SessionConfigKind::Select(select), SessionConfigOptionValue::ValueId { value }) => {
            select_values(&select.options)
                .iter()
                .any(|option| &option.value == value)
        }
        _ => false,
    }
}

/// What an agent offered in a project the last time it connected: its modes
/// and config options, as `session/new` reported them, and the values they
/// were on. Read while no connection is live, so the menu can list them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Offers {
    pub modes: Option<SessionModeState>,
    pub config: Vec<SessionConfigOption>,
}

impl Offers {
    /// These offers with `choices` on them, where the agent still offers them.
    pub fn with(&self, choices: &Choices) -> Self {
        let mut offers = self.clone();
        if let Some(mode) = choices.mode.as_deref()
            && let Some(modes) = offers.modes.as_mut()
            && modes.available_modes.iter().any(|m| &*m.id == mode)
        {
            modes.current_mode_id = mode.into();
        }
        for option in &mut offers.config {
            if let Some(value) = choices.config.get(&*option.id)
                && supports(option, value)
            {
                adopt(option, value.clone());
            }
        }
        offers
    }
}

impl Offers {
    pub fn is_empty(&self) -> bool {
        self.modes.is_none() && self.config.is_empty()
    }
}
