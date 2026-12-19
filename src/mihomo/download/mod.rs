cfg_select! {
    unix => {
        mod asset;
        mod install;
        #[cfg(target_os = "linux")]
        mod linux;
        mod unix;

        pub use unix::run;
    }
    _ => {
        pub async fn run(
            _: &crate::config::Config,
            _: Option<&str>,
            _: Option<&str>,
            _: Option<std::path::PathBuf>,
        ) -> anyhow::Result<()> {
            anyhow::bail!("Mihomo downloads are currently supported on Unix only")
        }
    }
}
