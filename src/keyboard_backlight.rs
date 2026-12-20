use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::logind;

const LED_ROOT: &str = "/sys/class/leds";
const PREFERRED_DEVICES: &[&str] = &["asus::kbd_backlight"];
const DEVICE_HINT: &str = "kbd_backlight";

/// Turn the keyboard backlight on at or below this ambient light level.
pub const ON_LUX: f64 = 20.0;
/// Turn the keyboard backlight off at or above this ambient light level.
/// The gap between `ON_LUX` and `OFF_LUX` prevents flicker near a threshold.
pub const OFF_LUX: f64 = 50.0;

/// The lowest non-zero LED level is enough in a dark room and saves power.
const ON_LEVEL: u64 = 1;

/// Keyboard backlight exposed by the Linux LED subsystem.
#[derive(Debug, Clone)]
pub struct KeyboardBacklight {
    base: PathBuf,
    name: String,
    max_raw: u64,
}

impl KeyboardBacklight {
    /// Discover a keyboard backlight LED. Systems without one return
    /// `Ok(None)`.
    pub fn discover() -> io::Result<Option<Self>> {
        Self::discover_in(Path::new(LED_ROOT))
    }

    fn discover_in(root: &Path) -> io::Result<Option<Self>> {
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };

        for name in PREFERRED_DEVICES {
            if let Ok(keyboard) = Self::at(root.join(name)) {
                return Ok(Some(keyboard));
            }
        }

        for entry in entries {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned)
            else {
                continue;
            };
            if !name.contains(DEVICE_HINT) {
                continue;
            }

            if let Ok(keyboard) = Self::at(entry.path()) {
                return Ok(Some(keyboard));
            }
        }

        Ok(None)
    }

    fn at(base: PathBuf) -> io::Result<Self> {
        let max_raw = read_number(&base.join("max_brightness"))?;
        if max_raw == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} has max_brightness=0", base.display()),
            ));
        }
        let name = base
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "invalid keyboard-backlight path: {}",
                        base.display()
                    ),
                )
            })?
            .to_owned();

        Ok(Self {
            base,
            name,
            max_raw,
        })
    }

    pub fn max_raw(&self) -> u64 {
        self.max_raw
    }

    pub fn current_raw(&self) -> io::Result<u64> {
        read_number(&self.base.join("brightness"))
    }

    /// Write a raw LED level through systemd-logind. This avoids requiring a
    /// privileged udev rule for the LED's root-owned sysfs attribute.
    pub fn set_raw(&self, raw: u64) -> io::Result<u64> {
        let raw = raw.min(self.max_raw);
        let brightness = u32::try_from(raw).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("keyboard LED value {raw} does not fit in a D-Bus u32"),
            )
        })?;
        logind::set_led_brightness(&self.name, brightness)?;
        Ok(raw)
    }

    pub fn set_on(&self) -> io::Result<u64> {
        self.set_raw(ON_LEVEL.min(self.max_raw))
    }

    pub fn set_off(&self) -> io::Result<u64> {
        self.set_raw(0)
    }
}

/// Choose a new raw LED level only when the hysteresis thresholds require it.
/// A non-zero current level is treated as an intentional choice and is left
/// unchanged while the ambient light remains in the dark range.
pub fn target_raw(max_raw: u64, lux: f64, current_raw: u64) -> Option<u64> {
    if lux.is_nan() {
        return None;
    }

    if lux <= ON_LUX {
        (current_raw == 0).then(|| ON_LEVEL.min(max_raw))
    } else if lux >= OFF_LUX {
        (current_raw != 0).then_some(0)
    } else {
        None
    }
}

fn read_number(path: &Path) -> io::Result<u64> {
    let value = fs::read_to_string(path)?;
    value.trim().parse::<u64>().map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid number in {}: {error}", path.display()),
        )
    })
}

#[cfg(test)]
mod tests {
    use std::{
        env,
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::*;

    #[test]
    fn target_turns_on_only_in_the_dark() {
        assert_eq!(target_raw(3, 0.0, 0), Some(1));
        assert_eq!(target_raw(3, ON_LUX, 0), Some(1));
        assert_eq!(target_raw(3, OFF_LUX, 0), None);
        assert_eq!(target_raw(3, 500.0, 0), None);
    }

    #[test]
    fn target_turns_off_only_in_bright_light() {
        assert_eq!(target_raw(3, 0.0, 1), None);
        assert_eq!(target_raw(3, ON_LUX, 3), None);
        assert_eq!(target_raw(3, OFF_LUX, 1), Some(0));
        assert_eq!(target_raw(3, 500.0, 3), Some(0));
    }

    #[test]
    fn target_keeps_the_previous_state_inside_the_hysteresis_gap() {
        let lux = (ON_LUX + OFF_LUX) / 2.0;
        assert_eq!(target_raw(3, lux, 0), None);
        assert_eq!(target_raw(3, lux, 1), None);
    }

    #[test]
    fn target_ignores_invalid_illuminance() {
        assert_eq!(target_raw(3, f64::NAN, 0), None);
        assert_eq!(target_raw(3, f64::INFINITY, 1), Some(0));
        assert_eq!(target_raw(3, f64::NEG_INFINITY, 0), Some(1));
    }

    #[test]
    fn discovers_the_preferred_led_and_reads_its_state() {
        let directory = temporary_directory("discover");
        let device = directory.join("asus::kbd_backlight");
        fs::create_dir_all(&device).unwrap();
        fs::write(device.join("max_brightness"), "3\n").unwrap();
        fs::write(device.join("brightness"), "2\n").unwrap();

        let keyboard =
            KeyboardBacklight::discover_in(&directory).unwrap().unwrap();
        assert_eq!(keyboard.max_raw(), 3);
        assert_eq!(keyboard.current_raw().unwrap(), 2);
        assert_eq!(keyboard.name, "asus::kbd_backlight");

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn discovers_a_generic_keyboard_led_name() {
        let directory = temporary_directory("generic");
        let device = directory.join("platform::kbd_backlight");
        fs::create_dir_all(&device).unwrap();
        fs::write(device.join("max_brightness"), "1\n").unwrap();

        assert!(
            KeyboardBacklight::discover_in(&directory)
                .unwrap()
                .is_some()
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_missing_led_root_means_no_keyboard_backlight() {
        let directory = temporary_directory("missing");
        assert!(
            KeyboardBacklight::discover_in(&directory)
                .unwrap()
                .is_none()
        );
    }

    fn temporary_directory(name: &str) -> PathBuf {
        env::temp_dir().join(format!(
            "autobl-keyboard-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
}
