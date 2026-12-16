use std::{
    error::Error,
    process,
    time::{Duration, SystemTime},
};

use autobl::{
    backlight::Backlight,
    cli::{self, Command, Options},
    control::{AutomaticControl, FAST_CHANGE_PERCENT, NORMAL_CHANGE_PERCENT},
    state::RuntimeState,
};
use tokio::{
    signal::unix::{SignalKind, signal},
    time::{Instant, MissedTickBehavior, interval_at},
};

const FAST_CHECK_SECONDS: u64 = 10;
const NORMAL_CHECK_SECONDS: u64 = 60;
const NORMAL_CHECK_TICKS: u64 = NORMAL_CHECK_SECONDS / FAST_CHECK_SECONDS;
const FAST_CHECK_INTERVAL: Duration = Duration::from_secs(FAST_CHECK_SECONDS);
const _: () = assert!(NORMAL_CHECK_SECONDS.is_multiple_of(FAST_CHECK_SECONDS));

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = match cli::parse(&args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("autobl: {error}");
            eprintln!("Try 'autobl --help' for usage.");
            process::exit(2);
        }
    };

    match options.command {
        Command::Help => {
            print!("{}", cli::usage());
            return;
        }
        Command::Version => {
            println!("autobl {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        _ => {}
    }

    let state = RuntimeState::new();
    if let Err(error) = run(options, &state).await {
        eprintln!("autobl: {error}");
        process::exit(1);
    }
}

async fn run(
    options: Options,
    state: &RuntimeState,
) -> Result<(), Box<dyn Error>> {
    match options.command {
        Command::Auto => run_auto(&options, state).await,
        Command::Set(percent) => {
            set_brightness(state, percent, options.dry_run)
        }
        Command::Up(amount) => {
            change_brightness(state, amount, true, options.dry_run)
        }
        Command::Down(amount) => {
            change_brightness(state, amount, false, options.dry_run)
        }
        Command::Current => print_current(),
        Command::Help | Command::Version => unreachable!(),
    }
}

async fn run_auto(
    options: &Options,
    state: &RuntimeState,
) -> Result<(), Box<dyn Error>> {
    let _daemon_lock = match state.try_daemon_lock()? {
        Some(lock) => lock,
        None => return Ok(()),
    };

    let mut control = AutomaticControl::new(state.clone(), options.dry_run);
    if options.once {
        return control.check(NORMAL_CHANGE_PERCENT);
    }

    // Apply the normal threshold once at startup, then use a single 10-second
    // timer for both cadences. Every sixth tick gets the normal threshold.
    let _ = control.check(NORMAL_CHANGE_PERCENT);

    let mut interval =
        interval_at(Instant::now() + FAST_CHECK_INTERVAL, FAST_CHECK_INTERVAL);
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut sigusr1 = signal(SignalKind::user_defined1())?;
    let mut tick: u64 = 0;

    loop {
        tokio::select! {
            _ = interval.tick() => {
                tick = tick.wrapping_add(1);
                let _ = control.check(threshold_for_tick(tick));
            }
            _ = sigusr1.recv() => {
                let _ = control.check(NORMAL_CHANGE_PERCENT);
            }
        }
    }
}

fn threshold_for_tick(tick: u64) -> u64 {
    if tick.is_multiple_of(NORMAL_CHECK_TICKS) {
        NORMAL_CHANGE_PERCENT
    } else {
        FAST_CHANGE_PERCENT
    }
}

fn set_brightness(
    state: &RuntimeState,
    percent: u32,
    dry_run: bool,
) -> Result<(), Box<dyn Error>> {
    let backlight = Backlight::discover()?;
    let target_raw = backlight.raw_for_percent(percent as u64);

    if dry_run {
        return Ok(());
    }

    let _adjustment_guard = state.lock_adjustment()?;
    backlight.set_raw(target_raw)?;
    suppress_auto(state)?;
    Ok(())
}

fn change_brightness(
    state: &RuntimeState,
    amount: u32,
    increase: bool,
    dry_run: bool,
) -> Result<(), Box<dyn Error>> {
    let backlight = Backlight::discover()?;
    let adjustment_guard = if dry_run {
        None
    } else {
        Some(state.lock_adjustment()?)
    };

    // Read the current value while holding the adjustment lock so a concurrent
    // automatic update cannot invalidate the relative calculation.
    let current_raw = backlight.current_raw()?;
    let target_raw =
        backlight.raw_after_change(current_raw, amount as u64, increase);

    if dry_run {
        return Ok(());
    }

    backlight.set_raw(target_raw)?;
    suppress_auto(state)?;
    drop(adjustment_guard);
    Ok(())
}

fn suppress_auto(state: &RuntimeState) -> Result<(), Box<dyn Error>> {
    state.mark_manual_adjustment(SystemTime::now())?;
    Ok(())
}

fn print_current() -> Result<(), Box<dyn Error>> {
    let backlight = Backlight::discover()?;
    println!("{}", backlight.current_percent()?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sixth_tick_uses_the_normal_threshold() {
        assert_eq!(NORMAL_CHECK_TICKS, 6);
        for tick in 1..=5 {
            assert_eq!(threshold_for_tick(tick), FAST_CHANGE_PERCENT);
        }
        assert_eq!(threshold_for_tick(6), NORMAL_CHANGE_PERCENT);
        assert_eq!(threshold_for_tick(12), NORMAL_CHANGE_PERCENT);
    }
}
