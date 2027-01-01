use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, FromArgMatches, Parser, ValueHint};

use crate::config::get_config_path;
use crate::config::runtime::runtime_path_for;
#[cfg(core_manage)]
use crate::mihomo::BackendError;

#[cfg(core_manage)]
mod core;
mod tui;
mod uninstall;
mod update;

#[derive(Debug, clap::Subcommand)]
enum Command {
    #[command(about = concat!("Update ", env!("CARGO_PKG_NAME")))]
    Update,
    /// Uninstall the managed Core and optionally remove mihomo-tui and local data.
    Uninstall,
    #[cfg(core_manage)]
    /// Manage the local Mihomo Core
    Core {
        #[command(subcommand)]
        action: core::Command,
    },
}

#[derive(Debug, clap::Args)]
struct TuiOptions {
    /// Path to config file, leave empty to use default path
    #[arg(short, long, value_name = "CONFIG_FILE", global = true)]
    config: Option<PathBuf>,

    /// Load and save runtime UI/proxy settings (no value means true; omitted uses config)
    #[arg(long, value_name = "BOOL", action = clap::ArgAction::Set, num_args = 0..=1, default_missing_value = "true")]
    runtime_config: Option<bool>,
}

#[derive(Parser, Debug)]
#[command(
    version = concat!(
        env!("CARGO_PKG_VERSION"), " - ",
        env!("VERGEN_GIT_DESCRIBE"), "(",
        env!("VERGEN_BUILD_DATE"), ")"
    ),
    about
)]
struct Args {
    #[command(flatten)]
    tui: TuiOptions,

    /// Deprecated. Use the `update` command instead.
    #[arg(long = "update")]
    legacy_update: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

impl Args {
    fn normalize_legacy_update(mut self) -> Self {
        if self.legacy_update {
            eprintln!("--update is deprecated. Use `{} update` instead.", env!("CARGO_PKG_NAME"),);
            self.command.get_or_insert(Command::Update);
        }
        self
    }
}

pub async fn run() -> anyhow::Result<ExitCode> {
    let args = parse()?.normalize_legacy_update();
    let result = match args.command {
        None => tui::run(args.tui).await,
        Some(Command::Update) => update::run(args.tui).await,
        Some(Command::Uninstall) => uninstall::run(args.tui.config, uninstall::Scope::All).await,
        #[cfg(core_manage)]
        Some(Command::Core { action }) => action.run(args.tui.config).await,
    };
    match result {
        Ok(()) => Ok(ExitCode::SUCCESS),
        #[cfg(core_manage)]
        Err(error) if matches!(error.downcast_ref(), Some(BackendError::Cancelled)) => {
            Ok(ExitCode::from(130))
        }
        Err(error) => error.downcast::<uninstall::Error>().map(ExitCode::from),
    }
}

fn parse() -> anyhow::Result<Args> {
    // Enhance the help message for the config argument
    let def = get_config_path();
    let runtime = runtime_path_for(&def);
    let help = format!(
        "Path to config file (default: {}). Runtime UI/proxy settings are saved to the \
         sidecar file next to it (default: {}), unless runtime-config is false",
        def.display(),
        runtime.display()
    );

    let cmd = Args::command()
        .mut_arg("config", |a| a.help(help).value_hint(ValueHint::FilePath).next_line_help(true));

    Ok(Args::from_arg_matches(&cmd.get_matches())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_subcommand_and_deprecated_flag_select_the_same_command() {
        for command in ["update", "--update"] {
            let args =
                Args::try_parse_from(["mihomo-tui", "--config", "custom.yaml", command]).unwrap();
            assert_eq!(args.legacy_update, command == "--update");
            let args = args.normalize_legacy_update();
            assert!(matches!(args.command, Some(Command::Update)));
            assert_eq!(args.tui.config, Some(PathBuf::from("custom.yaml")));
        }
    }

    #[test]
    fn runtime_config_accepts_an_optional_boolean_value() {
        let args = Args::try_parse_from(["mihomo-tui"]).unwrap();
        assert_eq!(args.tui.runtime_config, None);
        for (value, expected) in [("true", true), ("false", false)] {
            let args = Args::try_parse_from(["mihomo-tui", "--runtime-config", value]).unwrap();
            assert_eq!(args.tui.runtime_config, Some(expected));
            let option = format!("--runtime-config={value}");
            let args = Args::try_parse_from(["mihomo-tui", &option]).unwrap();
            assert_eq!(args.tui.runtime_config, Some(expected));
        }
        assert_eq!(
            Args::try_parse_from(["mihomo-tui", "--runtime-config"]).unwrap().tui.runtime_config,
            Some(true)
        );
        let args =
            Args::try_parse_from(["mihomo-tui", "--runtime-config", "--config", "custom.yaml"])
                .unwrap();
        assert_eq!(args.tui.runtime_config, Some(true));
        assert_eq!(args.tui.config, Some(PathBuf::from("custom.yaml")));
        for value in ["yes", "0", "invalid"] {
            assert!(Args::try_parse_from(["mihomo-tui", "--runtime-config", value]).is_err());
        }
    }

    #[cfg(core_manage)]
    #[test]
    fn core_install_accepts_an_optional_force_flag() {
        for (arguments, expected) in [
            (vec!["mihomo-tui", "core", "install"], false),
            (vec!["mihomo-tui", "core", "install", "--force"], true),
        ] {
            let args = Args::try_parse_from(arguments).unwrap();
            let Some(Command::Core { action: core::Command::Install { force } }) = args.command
            else {
                panic!("expected core install");
            };
            assert_eq!(force, expected);
        }
    }
}
