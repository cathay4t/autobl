use std::{error::Error, time::SystemTime};

use crate::{
    ambient::AmbientLightSensor,
    backlight::{Backlight, MAX_BRIGHTNESS_PERCENT, MIN_BRIGHTNESS_PERCENT},
    lid::LidSwitch,
    state::RuntimeState,
};

pub const FAST_CHANGE_PERCENT: u64 = 40;
pub const NORMAL_CHANGE_PERCENT: u64 = 10;

const MIN_LUX: f64 = 1.0;
const MAX_LUX: f64 = 133.0;
const AUTOMATIC_STEP_PERCENT: u64 = 10;

/// Long-lived automatic controller. Device discovery and the sensor scale are
/// cached so periodic checks only perform the reads needed for the decision.
pub struct AutomaticControl {
    state: RuntimeState,
    dry_run: bool,
    lid: Option<LidSwitch>,
    lid_discovered: bool,
    sensor: Option<AmbientLightSensor>,
    backlight: Option<Backlight>,
}

impl AutomaticControl {
    pub fn new(state: RuntimeState, dry_run: bool) -> Self {
        Self {
            state,
            dry_run,
            lid: None,
            lid_discovered: false,
            sensor: None,
            backlight: None,
        }
    }

    /// Adjust brightness only when the target differs from the current value
    /// by at least `minimum_change` percentage points.
    pub fn check(&mut self, minimum_change: u64) -> Result<(), Box<dyn Error>> {
        if self.lid_closed()? {
            return Ok(());
        }

        let Some(_adjustment_guard) = self.state.try_adjustment_lock()? else {
            return Ok(());
        };

        // Manual commands take the same adjustment lock before recording the
        // suppression deadline, so one check under the lock is sufficient.
        if self
            .state
            .suppression_remaining(SystemTime::now())?
            .is_some()
        {
            return Ok(());
        }

        let lux = self.read_lux()?;
        let target = target_percent(lux);
        let current = self.current_percent()?;

        if !needs_adjustment(current, target, minimum_change) {
            return Ok(());
        }
        if self.dry_run {
            return Ok(());
        }

        // The lid may have closed after the initial check.
        if self.lid_closed()? {
            return Ok(());
        }

        self.set_brightness(target)?;
        Ok(())
    }

    fn lid_closed(&mut self) -> Result<bool, Box<dyn Error>> {
        if !self.lid_discovered {
            self.lid = LidSwitch::discover()?;
            self.lid_discovered = true;
        }

        let Some(lid) = self.lid.as_ref() else {
            return Ok(false);
        };

        match lid.is_closed() {
            Ok(closed) => Ok(closed),
            Err(error) => {
                self.lid = None;
                self.lid_discovered = false;
                Err(error.into())
            }
        }
    }

    fn read_lux(&mut self) -> Result<f64, Box<dyn Error>> {
        if self.sensor.is_none() {
            self.sensor = Some(AmbientLightSensor::discover()?);
        }

        let result = self
            .sensor
            .as_ref()
            .expect("sensor was just set")
            .read_lux();
        match result {
            Ok(lux) => Ok(lux),
            Err(error) => {
                self.sensor = None;
                Err(error.into())
            }
        }
    }

    fn current_percent(&mut self) -> Result<u64, Box<dyn Error>> {
        if self.backlight.is_none() {
            self.backlight = Some(Backlight::discover()?);
        }

        let result = self
            .backlight
            .as_ref()
            .expect("backlight was just set")
            .current_percent();
        match result {
            Ok(percent) => Ok(percent),
            Err(error) => {
                self.backlight = None;
                Err(error.into())
            }
        }
    }

    fn set_brightness(&mut self, percent: u64) -> Result<(), Box<dyn Error>> {
        if self.backlight.is_none() {
            self.backlight = Some(Backlight::discover()?);
        }

        let result = self
            .backlight
            .as_ref()
            .expect("backlight was just set")
            .set_percent(percent);
        if result.is_err() {
            self.backlight = None;
        }
        result?;
        Ok(())
    }
}

/// Map ambient illuminance to one of the allowed automatic brightness levels.
/// The continuous value follows the original auto_bl curve, but the result is
/// rounded to 10% steps to avoid frequent small changes and visible flicker.
pub fn target_percent(lux: f64) -> u64 {
    let lux = lux.clamp(MIN_LUX, MAX_LUX);
    let position = (lux / MIN_LUX).ln() / (MAX_LUX / MIN_LUX).ln();
    let target = MIN_BRIGHTNESS_PERCENT as f64
        + (MAX_BRIGHTNESS_PERCENT - MIN_BRIGHTNESS_PERCENT) as f64
            * position
            * position;
    let continuous = target
        .round()
        .clamp(MIN_BRIGHTNESS_PERCENT as f64, MAX_BRIGHTNESS_PERCENT as f64)
        as u64;
    quantize_to_step(continuous)
}

fn quantize_to_step(percent: u64) -> u64 {
    let percent = percent.clamp(MIN_BRIGHTNESS_PERCENT, MAX_BRIGHTNESS_PERCENT);
    let offset = percent - MIN_BRIGHTNESS_PERCENT;
    let steps = (offset + AUTOMATIC_STEP_PERCENT / 2) / AUTOMATIC_STEP_PERCENT;
    (MIN_BRIGHTNESS_PERCENT + steps * AUTOMATIC_STEP_PERCENT)
        .clamp(MIN_BRIGHTNESS_PERCENT, MAX_BRIGHTNESS_PERCENT)
}

fn needs_adjustment(current: u64, target: u64, minimum_change: u64) -> bool {
    let current_is_in_range =
        (MIN_BRIGHTNESS_PERCENT..=MAX_BRIGHTNESS_PERCENT).contains(&current);
    !current_is_in_range || current.abs_diff(target) >= minimum_change
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_stays_inside_the_configured_range() {
        assert_eq!(target_percent(0.0), MIN_BRIGHTNESS_PERCENT);
        assert_eq!(target_percent(1.0), MIN_BRIGHTNESS_PERCENT);
        assert_eq!(target_percent(133.0), MAX_BRIGHTNESS_PERCENT);
        assert_eq!(target_percent(10_000.0), MAX_BRIGHTNESS_PERCENT);
    }

    #[test]
    fn target_increases_with_lux() {
        let mut previous = 0;
        for lux in [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 133.0] {
            let target = target_percent(lux);
            assert!(target >= previous);
            previous = target;
        }
    }

    #[test]
    fn automatic_target_uses_ten_percent_steps() {
        for lux in [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 133.0] {
            assert_eq!(target_percent(lux) % AUTOMATIC_STEP_PERCENT, 0);
        }
    }

    #[test]
    fn quantization_rounds_to_the_nearest_step() {
        assert_eq!(quantize_to_step(20), 20);
        assert_eq!(quantize_to_step(24), 20);
        assert_eq!(quantize_to_step(25), 30);
        assert_eq!(quantize_to_step(74), 70);
        assert_eq!(quantize_to_step(75), 80);
        assert_eq!(quantize_to_step(80), 80);
    }

    #[test]
    fn fast_checks_require_a_forty_point_change() {
        assert!(needs_adjustment(20, 60, FAST_CHANGE_PERCENT));
        assert!(needs_adjustment(20, 80, FAST_CHANGE_PERCENT));
        assert!(!needs_adjustment(20, 50, FAST_CHANGE_PERCENT));
        assert!(!needs_adjustment(30, 60, FAST_CHANGE_PERCENT));
    }

    #[test]
    fn normal_checks_require_a_ten_point_change() {
        assert!(needs_adjustment(20, 30, NORMAL_CHANGE_PERCENT));
        assert!(needs_adjustment(20, 60, NORMAL_CHANGE_PERCENT));
        assert!(!needs_adjustment(20, 29, NORMAL_CHANGE_PERCENT));
    }

    #[test]
    fn brightness_outside_the_allowed_range_is_always_corrected() {
        assert!(needs_adjustment(19, 20, NORMAL_CHANGE_PERCENT));
        assert!(needs_adjustment(81, 80, FAST_CHANGE_PERCENT));
    }

    #[test]
    fn corrected_scale_maps_raw_counts_to_lux() {
        // The sensor currently reports raw=123 and scale=0.1. That must be
        // interpreted as 123 lux, not 12.3 lux.
        let lux = 123.0 * crate::ambient::effective_scale(0.1);
        assert_eq!(target_percent(lux), 80);
    }
}
