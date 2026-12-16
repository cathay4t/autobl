use std::{
    fs, io,
    path::{Path, PathBuf},
};

const IIO_DEVICES_DIR: &str = "/sys/bus/iio/devices";
const ALS_NAME: &str = "als";
const BUGGY_SCALE: f64 = 0.1;
const CORRECTED_SCALE: f64 = 1.0;
const SCALE_EPSILON: f64 = 1e-9;

/// Ambient-light sensor exposed through the Linux IIO subsystem.
#[derive(Debug, Clone)]
pub struct AmbientLightSensor {
    directory: PathBuf,
    scale: f64,
}

impl AmbientLightSensor {
    pub fn discover() -> io::Result<Self> {
        Self::discover_in(Path::new(IIO_DEVICES_DIR))
    }

    fn discover_in(root: &Path) -> io::Result<Self> {
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let directory = entry.path();
            let name_path = directory.join("name");
            let Ok(name) = fs::read_to_string(&name_path) else {
                continue;
            };
            if name.trim() == ALS_NAME {
                let scale = read_scale(&directory)?;
                return Ok(Self { directory, scale });
            }
        }

        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no IIO ambient-light sensor named 'als' found",
        ))
    }

    pub fn read_lux(&self) -> io::Result<f64> {
        let raw = read_number(&self.directory.join("in_illuminance_raw"))?;
        Ok(raw * self.scale)
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }
}

fn read_scale(directory: &Path) -> io::Result<f64> {
    let scale = match read_number(&directory.join("in_illuminance_scale")) {
        Ok(scale) => scale,
        Err(error) if error.kind() == io::ErrorKind::NotFound => 1.0,
        Err(error) => return Err(error),
    };

    if !scale.is_finite() || scale <= 0.0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid ambient-light scale: {scale}"),
        ));
    }

    Ok(effective_scale(scale))
}

/// The kernel HID descriptor on this laptop reports 0.1 lux per count, but
/// the firmware actually reports whole lux. Ignore that one known-bad scale.
pub fn effective_scale(scale: f64) -> f64 {
    if (scale - BUGGY_SCALE).abs() < SCALE_EPSILON {
        CORRECTED_SCALE
    } else {
        scale
    }
}

fn read_number(path: &Path) -> io::Result<f64> {
    let value = fs::read_to_string(path)?;
    value.trim().parse::<f64>().map_err(|error| {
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
    fn fixes_the_known_buggy_scale() {
        assert_eq!(effective_scale(0.1), 1.0);
        assert_eq!(effective_scale(0.100_000_001), 1.0);
    }

    #[test]
    fn preserves_a_valid_scale() {
        assert_eq!(effective_scale(1.0), 1.0);
        assert_eq!(effective_scale(0.5), 0.5);
        assert_eq!(effective_scale(2.0), 2.0);
    }

    #[test]
    fn discovery_caches_the_corrected_scale() {
        let directory = temporary_directory("scale");
        let device = directory.join("iio:device0");
        fs::create_dir_all(&device).unwrap();
        fs::write(device.join("name"), "als\n").unwrap();
        fs::write(device.join("in_illuminance_scale"), "0.1\n").unwrap();
        fs::write(device.join("in_illuminance_raw"), "123\n").unwrap();

        let sensor = AmbientLightSensor::discover_in(&directory).unwrap();
        fs::write(device.join("in_illuminance_raw"), "50\n").unwrap();

        assert_eq!(sensor.read_lux().unwrap(), 50.0);
        fs::remove_dir_all(directory).unwrap();
    }

    fn temporary_directory(name: &str) -> PathBuf {
        env::temp_dir().join(format!(
            "autobl-ambient-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
}
