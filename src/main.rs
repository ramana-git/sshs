pub mod searchable;
pub mod ssh;
pub mod ssh_config;
#[cfg(test)]
mod test_support;
pub mod ui;

use anyhow::Result;
use clap::Parser;
use ui::{App, AppConfig};

const DEFAULT_READ_CONFIG_PATHS: [&str; 2] = ["/etc/ssh/ssh_config", "~/.ssh/config"];
const DEFAULT_WRITE_CONFIG_PATH: &str = "~/.ssh/config";

const AFTER_HELP: &str = "\
INTERACTIVE KEYS:
  a       Add a host
  e       Edit the selected host (blank keeps a value; '-' removes it)
  r       Reload SSH configuration files
  Enter   Connect to the selected host
  Esc     Quit

CONFIGURATION FILES:
  Without --config, sshs reads these files in order when they exist:
    1. /etc/ssh/ssh_config
    2. ~/.ssh/config
  The current directory is not searched automatically. Use --config ./PATH to
  opt in to a project-local file. Explicit paths replace the defaults and are
  read in command-line order.

CONFIGURATION WRITES:
  Without --config, new hosts are added to ~/.ssh/config.
  With one --config path, that file is updated.
  With multiple --config paths, sshs prompts for the destination.
  Existing hosts are edited in their original Host declaration, including files
  loaded through Include.

PROXY SETTINGS:
  The host editor supports ProxyJump and ProxyCommand. Use ProxyJump for ordinary
  jump hosts. ProxyCommand is intended for advanced proxy services and is run by
  OpenSSH through a shell; only enter commands you trust.";

#[derive(Parser, Debug)]
#[command(version, about, long_about = None, after_help = AFTER_HELP)]
#[allow(clippy::struct_excessive_bools)]
struct Args {
    /// SSH configuration file(s) to read and update
    #[arg(short, long, num_args = 1..)]
    config: Option<Vec<String>>,

    /// Show each host's configured `ProxyJump` or `ProxyCommand`
    #[arg(long, visible_alias = "show-proxy", default_value_t = false)]
    show_proxy_command: bool,

    /// Host search filter
    #[arg(short, long)]
    search: Option<String>,

    /// Sort hosts by hostname
    #[arg(long, default_value_t = true)]
    sort: bool,

    /// Fancy Levenshtein sort by edit distance
    #[arg(long, default_value_t = false)]
    sort_fancy: bool,

    /// Handlebars template of the command to execute
    #[arg(short, long)]
    template: Option<String>,

    /// Handlebars template of the command to execute when an SSH session starts
    #[arg(long, value_name = "TEMPLATE")]
    on_session_start_template: Option<String>,

    /// Handlebars template of the command to execute when an SSH session ends
    #[arg(long, value_name = "TEMPLATE")]
    on_session_end_template: Option<String>,

    /// Exit after ending the SSH session
    #[arg(short, long, default_value_t = false)]
    exit: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let use_source_config = args.config.is_some();
    let write_config_paths = args
        .config
        .clone()
        .unwrap_or_else(|| vec![DEFAULT_WRITE_CONFIG_PATH.to_string()]);
    let config_paths = args.config.unwrap_or_else(default_read_config_paths);

    let mut app = App::new(&AppConfig {
        config_paths,
        search_filter: args.search,
        sort_by_name: args.sort,
        sort_by_levenshtein: args.sort_fancy,
        show_proxy_command: args.show_proxy_command,
        command_template: args.template,
        use_source_config,
        write_config_paths,
        command_template_on_session_start: args.on_session_start_template,
        command_template_on_session_end: args.on_session_end_template,
        exit_after_ssh_session_ends: args.exit,
    })?;
    app.start()?;

    Ok(())
}

fn default_read_config_paths() -> Vec<String> {
    DEFAULT_READ_CONFIG_PATHS.map(str::to_string).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn default_config_is_not_treated_as_an_explicit_override() {
        let args = Args::try_parse_from(["sshs"]).unwrap();

        assert!(args.config.is_none());
        assert!(args.template.is_none());
        assert_eq!(
            default_read_config_paths(),
            ["/etc/ssh/ssh_config", "~/.ssh/config"]
        );
    }

    #[test]
    fn explicit_config_is_preserved_for_ssh_execution() {
        let args = Args::try_parse_from(["sshs", "--config", "custom.conf"]).unwrap();

        assert_eq!(args.config, Some(vec!["custom.conf".to_string()]));
    }

    #[test]
    fn help_describes_interactive_config_and_proxy_controls() {
        let help = Args::command().render_long_help().to_string();

        assert!(help.contains("INTERACTIVE KEYS:"));
        assert!(help.contains("1. /etc/ssh/ssh_config"));
        assert!(help.contains("2. ~/.ssh/config"));
        assert!(help.contains("current directory is not searched automatically"));
        assert!(help.contains("Explicit paths replace the defaults"));
        assert!(help.contains("Without --config, new hosts are added to ~/.ssh/config."));
        assert!(help.contains("loaded through Include."));
        assert!(help.contains("ProxyJump and ProxyCommand"));
        assert!(help.contains("--show-proxy-command"));
        assert!(help.contains("[alias: --show-proxy]"));
    }
}
