use std::{
    error::Error,
    time::{Duration, SystemTime},
};

use crate::{
    ambient::AmbientLightSensor,
    backlight::{Backlight, MAX_BRIGHTNESS_PERCENT, MIN_BRIGHTNESS_PERCENT},
    lid, log,
    state::RuntimeState,
};

const MIN_LUX: f64 = 1.0;
const MAX_LUX: f64 = 133.0;
const DEADBAND_PERCENT: u64 = 2;
const AUTOMATIC_STEP_PERCENT: u64 = 10;

/// Run one automatic brightness adjustment.
pub fn auto_once(
    state: &RuntimeState,
    dry_run: bool,
) -> Result<(), Box<dyn Error>> {
    if lid::is_closed()? {
        return Ok(());
    }

    let now = SystemTime::now();
    if let Some(remaining) = state.suppression_remaining(now)? {
        log_suppressed(remaining);
        return Ok(());
    }

    let Some(_adjustment_guard) = state.try_adjustment_lock()? else {
        log(
            "brightness adjustment is already in progress; skipping this cycle",
        );
        return Ok(());
    };

    // A manual command may have completed after the first check but before
    // this process acquired the adjustment lock. Check again under the lock.
    let now = SystemTime::now();
    if let Some(remaining) = state.suppression_remaining(now)? {
        log_suppressed(remaining);
        return Ok(());
    }

    let sensor = AmbientLightSensor::discover()?;
    let lux = sensor.read_lux()?;
    let target = target_percent(lux);
    let backlight = Backlight::discover()?;
    let current = backlight.current_percent()?;

    if !needs_adjustment(current, target) {
        log(format!(
            "ambient={lux:.2} lux target={target}% current={current}% (within \
             deadband)"
        ));
        return Ok(());
    }

    if dry_run {
        log(format!(
            "dry-run: ambient={lux:.2} lux target={target}% current={current}%"
        ));
        return Ok(());
    }

    // The lid may have closed after the initial check.
    if lid::is_closed()? {
        return Ok(());
    }

    let raw = backlight.set_percent(target)?;
    let written = backlight.percent_for_raw(raw);
    log(format!(
        "ambient={lux:.2} lux target={target}% current was {current}% (set to \
         {written}%)"
    ));
    Ok(())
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

fn needs_adjustment(current: u64, target: u64) -> bool {
    let current_is_in_range =
        (MIN_BRIGHTNESS_PERCENT..=MAX_BRIGHTNESS_PERCENT).contains(&current);
    !current_is_in_range || current.abs_diff(target) > DEADBAND_PERCENT
}

fn log_suppressed(remaining: Duration) {
    let minutes = remaining.as_secs().div_ceil(60).max(1);
    log(format!(
        "automatic adjustment suppressed by a manual change for another \
         {minutes} minute(s)"
    ));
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
    fn deadband_does_not_leave_brightness_outside_the_allowed_range() {
        assert!(!needs_adjustment(80, 78));
        assert!(!needs_adjustment(20, 21));
        assert!(needs_adjustment(81, 79));
        assert!(needs_adjustment(19, 20));
        assert!(needs_adjustment(50, 53));
    }

    #[test]
    fn corrected_scale_maps_raw_counts_to_lux() {
        // The sensor currently reports raw=123 and scale=0.1. That must be
        // interpreted as 123 lux, not 12.3 lux.
        let lux = 123.0 * crate::ambient::effective_scale(0.1);
        assert_eq!(target_percent(lux), 80);
    }
}
