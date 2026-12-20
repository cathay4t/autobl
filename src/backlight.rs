use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::logind;

pub const MIN_BRIGHTNESS_PERCENT: u64 = 20;
pub const MAX_BRIGHTNESS_PERCENT: u64 = 80;

const BACKLIGHT_ROOT: &str = "/sys/class/backlight";
const PREFERRED_DEVICES: &[&str] = &["amdgpu_bl1", "intel_backlight"];
const PERCENT_DENOMINATOR: u64 = 100;

/// Backlight controller hardcoded for the backlight devices on this laptop.
#[derive(Debug, Clone)]
pub struct Backlight {
    base: PathBuf,
    name: String,
    max_raw: u64,
}

impl Backlight {
    pub fn discover() -> io::Result<Self> {
        Self::discover_in(Path::new(BACKLIGHT_ROOT))
    }

    fn discover_in(root: &Path) -> io::Result<Self> {
        for name in PREFERRED_DEVICES {
            let base = root.join(name);
            if let Ok(backlight) = Self::at(base) {
                return Ok(backlight);
            }
        }

        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                if let Ok(backlight) = Self::at(entry.path()) {
                    return Ok(backlight);
                }
            }
        }

        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no usable backlight found under {BACKLIGHT_ROOT}"),
        ))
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
                    format!("invalid backlight path: {}", base.display()),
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

    pub fn current_percent(&self) -> io::Result<u64> {
        Ok(raw_to_percent(self.max_raw, self.current_raw()?))
    }

    pub fn raw_for_percent(&self, percent: u64) -> u64 {
        raw_for_percent(self.max_raw, percent)
    }

    pub fn raw_after_change(
        &self,
        current_raw: u64,
        amount: u64,
        increase: bool,
    ) -> u64 {
        raw_after_change(self.max_raw, current_raw, amount, increase)
    }

    pub fn percent_for_raw(&self, raw: u64) -> u64 {
        raw_to_percent(self.max_raw, raw)
    }

    /// Write a raw brightness value after clamping it to the hardcoded allowed
    /// range. Returns the value that was written.
    pub fn set_raw(&self, raw: u64) -> io::Result<u64> {
        let raw = clamp_raw(self.max_raw, raw);
        let brightness = u32::try_from(raw).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("brightness value {raw} does not fit in a D-Bus u32"),
            )
        })?;
        logind::set_backlight_brightness(&self.name, brightness)?;
        Ok(raw)
    }

    pub fn set_percent(&self, percent: u64) -> io::Result<u64> {
        self.set_raw(self.raw_for_percent(percent))
    }
}

pub fn raw_for_percent(max_raw: u64, percent: u64) -> u64 {
    let percent = percent.clamp(MIN_BRIGHTNESS_PERCENT, MAX_BRIGHTNESS_PERCENT);
    let raw = max_raw.saturating_mul(percent) / PERCENT_DENOMINATOR;
    clamp_raw(max_raw, raw)
}

pub fn raw_after_change(
    max_raw: u64,
    current_raw: u64,
    amount: u64,
    increase: bool,
) -> u64 {
    let delta = max_raw.saturating_mul(amount.min(100)) / PERCENT_DENOMINATOR;
    let raw = if increase {
        current_raw.saturating_add(delta)
    } else {
        current_raw.saturating_sub(delta)
    };
    clamp_raw(max_raw, raw)
}

pub fn raw_to_percent(max_raw: u64, raw: u64) -> u64 {
    if max_raw == 0 {
        return 0;
    }
    raw.saturating_mul(PERCENT_DENOMINATOR) / max_raw
}

fn clamp_raw(max_raw: u64, raw: u64) -> u64 {
    let min = min_raw(max_raw);
    let max = max_raw_allowed(max_raw);
    raw.clamp(min, max)
}

fn min_raw(max_raw: u64) -> u64 {
    let raw = max_raw
        .saturating_mul(MIN_BRIGHTNESS_PERCENT)
        .div_ceil(PERCENT_DENOMINATOR);
    raw.max(1).min(max_raw)
}

fn max_raw_allowed(max_raw: u64) -> u64 {
    let raw =
        max_raw.saturating_mul(MAX_BRIGHTNESS_PERCENT) / PERCENT_DENOMINATOR;
    raw.max(min_raw(max_raw)).min(max_raw)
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
    use super::*;

    const MAX: u64 = 400_000;

    #[test]
    fn percent_is_clamped_to_the_configured_range() {
        assert_eq!(raw_for_percent(MAX, 0), 80_000);
        assert_eq!(raw_for_percent(MAX, 10), 80_000);
        assert_eq!(raw_for_percent(MAX, 20), 80_000);
        assert_eq!(raw_for_percent(MAX, 75), 300_000);
        assert_eq!(raw_for_percent(MAX, 80), 320_000);
        assert_eq!(raw_for_percent(MAX, 100), 320_000);
    }

    #[test]
    fn relative_changes_are_clamped() {
        assert_eq!(raw_after_change(MAX, 200_000, 5, true), 220_000);
        assert_eq!(raw_after_change(MAX, 200_000, 5, false), 180_000);
        assert_eq!(raw_after_change(MAX, 320_000, 5, true), 320_000);
        assert_eq!(raw_after_change(MAX, 80_000, 5, false), 80_000);
        assert_eq!(raw_after_change(MAX, 320_000, 100, false), 80_000);
    }

    #[test]
    fn percent_conversion_uses_the_raw_maximum() {
        assert_eq!(raw_to_percent(MAX, 0), 0);
        assert_eq!(raw_to_percent(MAX, 80_000), 20);
        assert_eq!(raw_to_percent(MAX, 200_000), 50);
        assert_eq!(raw_to_percent(MAX, 320_000), 80);
        assert_eq!(raw_to_percent(MAX, MAX), 100);
    }
}
