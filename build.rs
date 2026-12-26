use anyhow::Result;
use vergen_gitcl::{Build, Emitter, Gitcl};

fn main() -> Result<()> {
    println!("cargo::rustc-check-cfg=cfg(core_manage)");
    println!("cargo::rerun-if-env-changed=SCHEMA_TARGET_OS");

    // Generate the Android schema on the host using the same configuration as Android builds.
    // The variable is ignored in release builds so it can never strip `core_manage` from a binary.
    let schema_android = cfg!(feature = "schema")
        && std::env::var("PROFILE")? != "release"
        && std::env::var("SCHEMA_TARGET_OS").as_deref() == Ok("android");
    if std::env::var("CARGO_CFG_TARGET_OS")? != "android" && !schema_android {
        println!("cargo::rustc-cfg=core_manage");
    }

    let build = Build::all_build();
    let git = Gitcl::all_git();
    Emitter::default().add_instructions(&build)?.add_instructions(&git)?.emit()
}
