//! Fork-only: 0.6.4 saved rules while saying it did not run them. The first build that does run
//! them switches those off once and records it in the settings store. Until that record is there,
//! neither the app nor the command line runs a rule.

use serde_json::{Map, Value};

pub const SECTION: &str = "forkEarlierAutomations";
pub const SETTLED: &str = "settled";
pub const SWITCHED_OFF: &str = "switchedOff";

pub fn settled(store: &Map<String, Value>) -> bool {
    store
        .get(SECTION)
        .and_then(|section| section.get(SETTLED))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}
