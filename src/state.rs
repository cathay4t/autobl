use std::{
    env,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const MANUAL_SUPPRESSION: Duration = Duration::from_secs(30 * 60);

const STATE_DIR_ENV: &str = "AUTOBL_STATE_DIR";
const DAEMON_LOCK_FILE: &str = "daemon.lock";
const ADJUSTMENT_LOCK_FILE: &str = "adjustment.lock";
const SUPPRESSION_FILE: &str = "manual-suppression-until";

/// Runtime files shared by the daemon and the short-lived manual commands.
#[derive(Debug, Clone)]
pub struct RuntimeState {
    directory: PathBuf,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeState {
    pub fn new() -> Self {
        Self {
            directory: default_state_directory(),
        }
    }

    #[cfg(test)]
    pub fn at(directory: PathBuf) -> Self {
        Self { directory }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Try to become the single automatic-control daemon.
    pub fn try_daemon_lock(&self) -> io::Result<Option<File>> {
        self.try_lock(DAEMON_LOCK_FILE)
    }

    /// Try to lock the brightness-adjustment critical section. The daemon
    /// skips a cycle rather than blocking behind a manual command.
    pub fn try_adjustment_lock(&self) -> io::Result<Option<File>> {
        self.try_lock(ADJUSTMENT_LOCK_FILE)
    }

    /// Block until the brightness-adjustment critical section is available.
    pub fn lock_adjustment(&self) -> io::Result<File> {
        let file = self.open_lock(ADJUSTMENT_LOCK_FILE)?;
        file.lock()?;
        Ok(file)
    }

    /// Record that a manual adjustment happened. Automatic control stays off
    /// until the returned deadline.
    pub fn mark_manual_adjustment(
        &self,
        now: SystemTime,
    ) -> io::Result<SystemTime> {
        self.ensure_directory()?;
        let until = now.checked_add(MANUAL_SUPPRESSION).ok_or_else(|| {
            io::Error::other("manual suppression deadline overflowed")
        })?;
        let seconds = until
            .duration_since(UNIX_EPOCH)
            .map_err(|error| {
                io::Error::other(format!(
                    "system clock is before epoch: {error}"
                ))
            })?
            .as_secs();
        fs::write(self.suppression_path(), format!("{seconds}\n"))?;
        Ok(until)
    }

    /// Return how long automatic control remains suppressed, if it is active.
    pub fn suppression_remaining(
        &self,
        now: SystemTime,
    ) -> io::Result<Option<Duration>> {
        let path = self.suppression_path();
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };

        let deadline = parse_deadline(&contents).or_else(|| {
            let modified = fs::metadata(&path).ok()?.modified().ok()?;
            modified.checked_add(MANUAL_SUPPRESSION)
        });

        Ok(deadline.and_then(|deadline| remaining_until(deadline, now)))
    }

    fn try_lock(&self, name: &str) -> io::Result<Option<File>> {
        let file = self.open_lock(name)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    fn open_lock(&self, name: &str) -> io::Result<File> {
        self.ensure_directory()?;
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.directory.join(name))
    }

    fn ensure_directory(&self) -> io::Result<()> {
        fs::create_dir_all(&self.directory)
    }

    fn suppression_path(&self) -> PathBuf {
        self.directory.join(SUPPRESSION_FILE)
    }
}

fn default_state_directory() -> PathBuf {
    if let Some(directory) =
        env::var_os(STATE_DIR_ENV).filter(|value| !value.is_empty())
    {
        return PathBuf::from(directory);
    }

    let mut candidates = Vec::new();
    if let Some(runtime_directory) =
        env::var_os("XDG_RUNTIME_DIR").filter(|value| !value.is_empty())
    {
        candidates.push(PathBuf::from(runtime_directory).join("autobl"));
    }

    let uid = fs::metadata("/proc/self")
        .map(|metadata| metadata.uid())
        .unwrap_or(0);
    candidates.push(env::temp_dir().join(format!("autobl-{uid}")));

    for candidate in &candidates {
        if directory_is_writable(candidate) {
            return candidate.clone();
        }
    }

    candidates
        .pop()
        .expect("at least one state directory candidate")
}

fn directory_is_writable(directory: &Path) -> bool {
    if fs::create_dir_all(directory).is_err() {
        return false;
    }

    let probe = directory.join(format!(".write-test-{}", std::process::id()));
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(probe);
            true
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => true,
        Err(_) => false,
    }
}

fn parse_deadline(contents: &str) -> Option<SystemTime> {
    let seconds = contents.trim().parse::<u64>().ok()?;
    UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
}

fn remaining_until(deadline: SystemTime, now: SystemTime) -> Option<Duration> {
    deadline
        .duration_since(now)
        .ok()
        .filter(|remaining| !remaining.is_zero())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_stored_deadline() {
        assert_eq!(
            parse_deadline("2000\n"),
            UNIX_EPOCH.checked_add(Duration::from_secs(2000))
        );
        assert_eq!(parse_deadline("not-a-time"), None);
    }

    #[test]
    fn reports_only_future_deadlines() {
        let now = UNIX_EPOCH + Duration::from_secs(1000);
        assert_eq!(
            remaining_until(UNIX_EPOCH + Duration::from_secs(1100), now),
            Some(Duration::from_secs(100))
        );
        assert_eq!(remaining_until(now, now), None);
        assert_eq!(
            remaining_until(UNIX_EPOCH + Duration::from_secs(900), now),
            None
        );
    }

    #[test]
    fn manual_adjustment_state_round_trips() {
        let directory = env::temp_dir().join(format!(
            "autobl-state-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let state = RuntimeState::at(directory.clone());
        let now = SystemTime::now();
        let deadline = state.mark_manual_adjustment(now).unwrap();
        let remaining = state.suppression_remaining(now).unwrap().unwrap();

        assert!(remaining <= MANUAL_SUPPRESSION);
        assert!(remaining > MANUAL_SUPPRESSION - Duration::from_secs(5));
        assert!(state.suppression_remaining(deadline).unwrap().is_none());

        fs::remove_dir_all(directory).unwrap();
    }
}
