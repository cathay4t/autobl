#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Auto,
    Set(u32),
    Up(u32),
    Down(u32),
    Current,
    Help,
    Version,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub command: Command,
    pub dry_run: bool,
    pub once: bool,
}

pub fn usage() -> &'static str {
    "\
Usage:
  autobl [--once] [--dry-run]
  autobl s PERCENT [--dry-run]
  autobl up PERCENT [--dry-run]
  autobl down PERCENT [--dry-run]
  autobl c
  autobl --help
  autobl --version

Commands:
  s, set PERCENT     Set screen brightness. The result is clamped to 20..80%.
  up PERCENT         Increase brightness by PERCENT of full range.
  down PERCENT       Decrease brightness by PERCENT of full range.
  c, current         Print the current brightness percentage.

Options:
  --once             Run one automatic check and exit.
  --dry-run          Do not write brightness changes.
  -h, --help         Show this help.
  -V, --version      Show the version.

Manual adjustments suppress automatic control for 30 minutes.
"
}

pub fn parse(args: &[String]) -> Result<Options, String> {
    let mut dry_run = false;
    let mut once = false;
    let mut positional = Vec::new();

    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        match arg.as_str() {
            "-h" | "--help" => {
                return Ok(Options {
                    command: Command::Help,
                    dry_run,
                    once,
                });
            }
            "-V" | "--version" => {
                return Ok(Options {
                    command: Command::Version,
                    dry_run,
                    once,
                });
            }
            "--dry-run" => dry_run = true,
            "--once" => once = true,
            _ if arg.starts_with('-') => {
                return Err(format!("unknown option: {arg}"));
            }
            _ => positional.push(arg.as_str()),
        }
        index += 1;
    }

    let command = match positional.as_slice() {
        [] => Command::Auto,
        [subcommand] if *subcommand == "c" || *subcommand == "current" => {
            Command::Current
        }
        [subcommand, value] if *subcommand == "s" || *subcommand == "set" => {
            Command::Set(parse_percent(value)?)
        }
        [subcommand, value] if *subcommand == "up" => {
            Command::Up(parse_percent(value)?)
        }
        [subcommand, value] if *subcommand == "down" => {
            Command::Down(parse_percent(value)?)
        }
        [subcommand, ..]
            if *subcommand == "s"
                || *subcommand == "set"
                || *subcommand == "up"
                || *subcommand == "down" =>
        {
            return Err(format!(
                "{subcommand} requires exactly one percentage"
            ));
        }
        [subcommand, ..] if *subcommand == "c" || *subcommand == "current" => {
            return Err("current does not take arguments".to_owned());
        }
        [subcommand, ..] => {
            return Err(format!("unknown command: {subcommand}"));
        }
    };

    if once && command != Command::Auto {
        return Err("--once is only valid for automatic mode".to_owned());
    }
    Ok(Options {
        command,
        dry_run,
        once,
    })
}

fn parse_percent(value: &str) -> Result<u32, String> {
    let percent = value
        .parse::<u32>()
        .map_err(|_| format!("invalid percentage: {value}"))?;
    if percent > 100 {
        return Err(format!("percentage must be between 0 and 100: {value}"));
    }
    Ok(percent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn parses_manual_commands() {
        assert_eq!(
            parse(&args(&["s", "75"])).unwrap().command,
            Command::Set(75)
        );
        assert_eq!(parse(&args(&["up", "5"])).unwrap().command, Command::Up(5));
        assert_eq!(
            parse(&args(&["down", "5"])).unwrap().command,
            Command::Down(5)
        );
        assert_eq!(parse(&args(&["c"])).unwrap().command, Command::Current);
    }

    #[test]
    fn parses_auto_options() {
        let options = parse(&args(&["--once", "--dry-run"])).unwrap();
        assert_eq!(options.command, Command::Auto);
        assert!(options.once);
        assert!(options.dry_run);
    }

    #[test]
    fn rejects_invalid_percentages() {
        assert!(parse(&args(&["s", "101"])).is_err());
        assert!(parse(&args(&["up"])).is_err());
        assert!(parse(&args(&["down", "x"])).is_err());
    }

    #[test]
    fn rejects_auto_options_for_manual_commands() {
        assert!(parse(&args(&["--once", "s", "75"])).is_err());
    }

    #[test]
    fn rejects_the_removed_interval_option() {
        assert!(parse(&args(&["--interval", "10"])).is_err());
    }
}
