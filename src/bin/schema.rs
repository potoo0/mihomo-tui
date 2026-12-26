use std::path::Path;

use anyhow::{Context, Result};
use mihomo_tui::{Config, SCHEMA_FILE};

fn main() -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(".config").join(SCHEMA_FILE);
    let schema = schemars::schema_for!(Config);
    let json = serde_json::to_string_pretty(&schema)?;
    std::fs::write(&path, format!("{json}\n"))
        .with_context(|| format!("Failed to write {}", path.display()))?;
    println!("Generated {}", path.display());
    Ok(())
}
