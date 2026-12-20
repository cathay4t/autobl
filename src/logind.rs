use std::io;

use zbus::blocking::Connection;

const LOGIND_DESTINATION: &str = "org.freedesktop.login1";
const LOGIND_SESSION_PATH: &str = "/org/freedesktop/login1/session/auto";
const LOGIND_SESSION_INTERFACE: &str = "org.freedesktop.login1.Session";
const BACKLIGHT_SUBSYSTEM: &str = "backlight";
const LED_SUBSYSTEM: &str = "leds";

/// Set a display backlight through systemd-logind's per-session D-Bus
/// interface. This is the unprivileged replacement for writing sysfs as root.
pub fn set_backlight_brightness(
    device: &str,
    brightness: u32,
) -> io::Result<()> {
    set_brightness(BACKLIGHT_SUBSYSTEM, device, brightness)
}

/// Set an LED through systemd-logind's per-session D-Bus interface. logind
/// supports the `leds` subsystem in addition to `backlight`.
pub fn set_led_brightness(device: &str, brightness: u32) -> io::Result<()> {
    set_brightness(LED_SUBSYSTEM, device, brightness)
}

fn set_brightness(
    subsystem: &str,
    device: &str,
    brightness: u32,
) -> io::Result<()> {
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
            &(subsystem, device, brightness),
        )
        .map_err(|error| {
            io::Error::other(format!(
                "systemd-logind SetBrightness failed for \
                 {subsystem}:{device}: {error}"
            ))
        })?;

    Ok(())
}
