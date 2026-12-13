use anyhow::{Context, Result};

pub fn generate_id(prefix: &str) -> Result<String> {
    let mut random = [0; 4];
    getrandom::fill(&mut random).with_context(|| format!("Could not generate ID for {prefix}"))?;
    Ok(format!("{prefix}-{:08x}", u32::from_be_bytes(random)))
}
