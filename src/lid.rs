use std::{
    fs, io,
    path::{Path, PathBuf},
};

const LID_ROOT: &str = "/proc/acpi/button/lid";
const STATE_FILE: &str = "state";

/// ACPI lid switch exposed through procfs.
#[derive(Debug, Clone)]
pub struct LidSwitch {
    state_path: PathBuf,
}

impl LidSwitch {
    pub fn discover() -> io::Result<Option<Self>> {
        Self::discover_in(Path::new(LID_ROOT))
    }

    fn discover_in(root: &Path) -> io::Result<Option<Self>> {
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };

        for entry in entries {
            let state_path = entry?.path().join(STATE_FILE);
            if state_path.is_file() {
                return Ok(Some(Self { state_path }));
            }
        }

        Ok(None)
    }

    pub fn is_closed(&self) -> io::Result<bool> {
        let contents = fs::read_to_string(&self.state_path)?;
        parse_state(&contents).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "invalid lid state in {}: {}",
                    self.state_path.display(),
                    contents.trim()
                ),
            )
        })
    }
}

/// Return whether a lid is present and closed. Systems without an ACPI lid
/// switch are treated as open.
pub fn is_closed() -> io::Result<bool> {
    match LidSwitch::discover()? {
        Some(lid) => lid.is_closed(),
        None => Ok(false),
    }
}

fn parse_state(contents: &str) -> Option<bool> {
    let state = contents.trim();
    let state = state.strip_prefix("state:").unwrap_or(state).trim();
    match state {
        "closed" => Some(true),
        "open" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::{
        env,
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::*;

    #[test]
    fn parses_acpi_lid_states() {
        assert_eq!(parse_state("state:      closed\n"), Some(true));
        assert_eq!(parse_state("state: open\n"), Some(false));
        assert_eq!(parse_state("closed\n"), Some(true));
        assert_eq!(parse_state("unknown\n"), None);
    }

    #[test]
    fn treats_a_missing_lid_root_as_open() {
        let root = temporary_directory("missing-lid");
        assert!(LidSwitch::discover_in(&root).unwrap().is_none());
        assert!(!is_closed_in(&root).unwrap());
    }

    #[test]
    fn discovers_a_closed_lid() {
        let root = temporary_directory("closed-lid").join("lid");
        fs::create_dir_all(root.join("LID")).unwrap();
        fs::write(root.join("LID").join(STATE_FILE), "state: closed\n")
            .unwrap();

        let lid = LidSwitch::discover_in(&root).unwrap().unwrap();
        assert!(lid.is_closed().unwrap());
        assert!(is_closed_in(&root).unwrap());

        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    fn is_closed_in(root: &Path) -> io::Result<bool> {
        match LidSwitch::discover_in(root)? {
            Some(lid) => lid.is_closed(),
            None => Ok(false),
        }
    }

    fn temporary_directory(name: &str) -> PathBuf {
        env::temp_dir().join(format!(
            "autobl-lid-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
}
