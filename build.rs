use anyhow::Result;
use vergen_gitcl::{Build, Emitter, Gitcl};

fn main() -> Result<()> {
    println!("cargo::rustc-check-cfg=cfg(core_manage)");
    if std::env::var("CARGO_CFG_TARGET_OS")? != "android" {
        println!("cargo::rustc-cfg=core_manage");
    }

    let build = Build::all_build();
    let git = Gitcl::all_git();
    Emitter::default().add_instructions(&build)?.add_instructions(&git)?.emit()
}
