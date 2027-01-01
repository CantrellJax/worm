//! Fork-only: 0.6.4 saved rules while saying it did not run them. The first build that does run
//! them switches those off once and records it in the settings store. Until that record is there,
//! neither the app nor the command line runs a rule.
//!
//! 0.6.4 still opens the same settings after a downgrade and keeps that record, but it writes the
//! rules as a whole, which drops [`SAVED_HERE`]. Rules without that mark count as saved by it.

use serde_json::{Map, Value};

pub const SECTION: &str = "forkEarlierAutomations";
pub const SETTLED: &str = "settled";
pub const SWITCHED_OFF: &str = "switchedOff";

/// Set inside the saved rules by a build that runs them.
pub const SAVED_HERE: &str = "forkRunsRules";

pub fn settled(store: &Map<String, Value>) -> bool {
    let is_true = |section: &str, key: &str| {
        store
            .get(section)
            .and_then(|section| section.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    let any_rules = store
        .get("automations")
        .and_then(|automations| automations.get("rules"))
        .and_then(Value::as_array)
        .is_some_and(|rules| !rules.is_empty());
    is_true(SECTION, SETTLED) && (!any_rules || is_true("automations", SAVED_HERE))
}

/// Marks the saved rules as written by this build. No rules need no mark.
pub fn mark_saved_here(automations: &mut Value) {
    let any_rules = automations
        .get("rules")
        .and_then(Value::as_array)
        .is_some_and(|rules| !rules.is_empty());
    if any_rules && let Some(automations) = automations.as_object_mut() {
        automations.insert(SAVED_HERE.into(), Value::Bool(true));
    }
}
