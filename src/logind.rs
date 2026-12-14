use std::io;

use zbus::blocking::Connection;

const LOGIND_DESTINATION: &str = "org.freedesktop.login1";
const LOGIND_SESSION_PATH: &str = "/org/freedesktop/login1/session/auto";
const LOGIND_SESSION_INTERFACE: &str = "org.freedesktop.login1.Session";
const BACKLIGHT_SUBSYSTEM: &str = "backlight";

/// Set a backlight through systemd-logind's per-session D-Bus interface.
/// This is the unprivileged replacement for writing sysfs with sudo.
pub fn set_brightness(device: &str, brightness: u32) -> io::Result<()> {
    let connection = Connection::system().map_err(|error| {
        io::Error::other(format!(
            "failed to connect to the system D-Bus: {error}"
        ))
    })?;

    connection
        .call_method(
            Some(LOGIND_DESTINATION),
            LOGIND_SESSION_PATH,
            Some(LOGIND_SESSION_INTERFACE),
            "SetBrightness",
            &(BACKLIGHT_SUBSYSTEM, device, brightness),
        )
        .map_err(|error| {
            io::Error::other(format!(
                "systemd-logind SetBrightness failed for \
                 {BACKLIGHT_SUBSYSTEM}:{device}: {error}"
            ))
        })?;

    Ok(())
}
