pub mod applied;
pub mod compose;
pub mod editable_fields;
pub mod overrides;
pub mod profile;
mod yaml_merge;

// Serialize changes to Profile bindings with deletion of the referenced overrides.
static OVERRIDE_BINDINGS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
