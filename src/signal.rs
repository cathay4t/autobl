use std::{
    ffi::{c_int, c_ulong, c_void},
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    sync::atomic::{AtomicI32, Ordering},
    time::{Duration, Instant},
};

// Linux signal number for SIGUSR1.
const SIGUSR1: c_int = 10;
const SIG_ERR: usize = usize::MAX;
const O_NONBLOCK: c_int = 0o4000;
const O_CLOEXEC: c_int = 0o2000000;
const POLLIN: i16 = 0x0001;

static WAKE_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    fn pipe2(fds: *mut c_int, flags: c_int) -> c_int;
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    fn signal(signum: c_int, handler: usize) -> usize;
    fn __errno_location() -> *mut c_int;

    #[cfg(test)]
    fn raise(sig: c_int) -> c_int;
}

/// Wakeup handle for `SIGUSR1` delivered to the daemon.
///
/// The signal handler writes to an internal pipe so the main loop can wait
/// with a timeout and wake up immediately without doing unsafe work in the
/// handler.
pub struct SignalWakeup {
    read_fd: OwnedFd,
    _write_fd: OwnedFd,
    previous_handler: usize,
}

impl SignalWakeup {
    /// Install the `SIGUSR1` handler and return a handle for waiting on it.
    pub fn install() -> io::Result<Self> {
        let mut fds = [-1; 2];
        // SAFETY: `fds` points to two writable integers.
        let result = unsafe { pipe2(fds.as_mut_ptr(), O_NONBLOCK | O_CLOEXEC) };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }

        // SAFETY: `pipe2` initialized both descriptors on success.
        let read_fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        // SAFETY: `pipe2` initialized both descriptors on success.
        let write_fd = unsafe { OwnedFd::from_raw_fd(fds[1]) };

        WAKE_WRITE_FD.store(write_fd.as_raw_fd(), Ordering::SeqCst);
        // SAFETY: `handle_usr1` has the C signal-handler signature.
        let previous_handler =
            unsafe { signal(SIGUSR1, handle_usr1 as *const () as usize) };
        if previous_handler == SIG_ERR {
            WAKE_WRITE_FD.store(-1, Ordering::SeqCst);
            return Err(io::Error::last_os_error());
        }

        Ok(Self {
            read_fd,
            _write_fd: write_fd,
            previous_handler,
        })
    }

    /// Wait for `SIGUSR1` until `timeout` elapses.
    ///
    /// Returns `true` if a signal arrived before the timeout and `false` when
    /// the timeout elapsed first.
    pub fn wait(&self, timeout: Duration) -> io::Result<bool> {
        let deadline = Instant::now().checked_add(timeout);

        loop {
            let remaining = deadline.map(|deadline| {
                deadline.saturating_duration_since(Instant::now())
            });
            let timeout_ms = remaining
                .map(|remaining| {
                    let millis = remaining.as_nanos().div_ceil(1_000_000);
                    millis.min(c_int::MAX as u128) as c_int
                })
                .unwrap_or(c_int::MAX);

            let mut poll_fd = PollFd {
                fd: self.read_fd.as_raw_fd(),
                events: POLLIN,
                revents: 0,
            };
            // SAFETY: `poll_fd` is valid for the duration of the call and
            // `poll` only writes to its `revents` field.
            let result = unsafe { poll(&mut poll_fd, 1, timeout_ms) };
            if result > 0 {
                if poll_fd.revents & POLLIN != 0 {
                    self.drain()?;
                    return Ok(true);
                }
                return Err(io::Error::other(format!(
                    "SIGUSR1 wakeup pipe reported unexpected poll events: \
                     {:#x}",
                    poll_fd.revents
                )));
            }
            if result == 0 {
                if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                    return Ok(false);
                }
                continue;
            }

            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
            // A signal interrupted `poll`; loop to check the wakeup pipe.
        }
    }

    fn drain(&self) -> io::Result<()> {
        let mut buffer = [0u8; 64];
        loop {
            // SAFETY: `buffer` is valid for writes of its full length.
            let result = unsafe {
                read(
                    self.read_fd.as_raw_fd(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                )
            };
            if result > 0 {
                continue;
            }
            if result == 0 {
                return Ok(());
            }

            let error = io::Error::last_os_error();
            match error.kind() {
                io::ErrorKind::WouldBlock => return Ok(()),
                io::ErrorKind::Interrupted => continue,
                _ => return Err(error),
            }
        }
    }
}

impl Drop for SignalWakeup {
    fn drop(&mut self) {
        // Stop new handler invocations from using the pipe before closing it.
        WAKE_WRITE_FD.store(-1, Ordering::SeqCst);
        // SAFETY: `previous_handler` is the value returned by `signal`.
        unsafe {
            signal(SIGUSR1, self.previous_handler);
        }
    }
}

extern "C" fn handle_usr1(_signal: c_int) {
    let fd = WAKE_WRITE_FD.load(Ordering::SeqCst);
    if fd < 0 {
        return;
    }

    let byte = 1u8;
    // `write` is async-signal-safe, and the pipe is nonblocking. Preserve
    // errno because the interrupted code may need it after EINTR.
    // SAFETY: `__errno_location` returns a valid thread-local errno pointer.
    let errno = unsafe { __errno_location() };
    // SAFETY: `errno` points to the thread-local errno value.
    let saved_errno = unsafe { *errno };
    // SAFETY: `byte` is valid for one byte and `fd` is an open pipe.
    unsafe {
        write(fd, (&byte as *const u8).cast(), 1);
        *errno = saved_errno;
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::Mutex,
        thread,
        time::{Duration, Instant},
    };

    use super::*;

    static SIGNAL_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn lock_tests() -> std::sync::MutexGuard<'static, ()> {
        SIGNAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    #[test]
    fn wait_times_out_without_a_signal() {
        let _guard = lock_tests();
        let wakeup = SignalWakeup::install().unwrap();
        let started = Instant::now();

        assert!(!wakeup.wait(Duration::from_millis(20)).unwrap());
        assert!(started.elapsed() >= Duration::from_millis(10));
    }

    #[test]
    fn sigusr1_wakes_wait_immediately() {
        let _guard = lock_tests();
        let wakeup = SignalWakeup::install().unwrap();
        let sender = thread::spawn(|| {
            thread::sleep(Duration::from_millis(50));
            // SAFETY: `raise` is called with a valid signal number.
            assert_eq!(unsafe { raise(SIGUSR1) }, 0);
        });

        let started = Instant::now();
        let woke = wakeup.wait(Duration::from_secs(5)).unwrap();
        sender.join().unwrap();

        assert!(woke);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn multiple_signals_are_coalesced() {
        let _guard = lock_tests();
        let wakeup = SignalWakeup::install().unwrap();

        // SAFETY: `raise` is called with a valid signal number.
        assert_eq!(unsafe { raise(SIGUSR1) }, 0);
        // SAFETY: `raise` is called with a valid signal number.
        assert_eq!(unsafe { raise(SIGUSR1) }, 0);

        assert!(wakeup.wait(Duration::from_secs(1)).unwrap());
        assert!(!wakeup.wait(Duration::from_millis(20)).unwrap());
    }
}
