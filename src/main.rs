use std::{error::Error, process, time::SystemTime};

use autobl::{
    backlight::Backlight,
    cli::{self, Command, Options},
    control, log,
    signal::SignalWakeup,
    state::{MANUAL_SUPPRESSION, RuntimeState},
};

fn main() {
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
    if let Err(error) = run(options, &state) {
        log(error);
        process::exit(1);
    }
}

fn run(options: Options, state: &RuntimeState) -> Result<(), Box<dyn Error>> {
    match options.command {
        Command::Auto => run_auto(&options, state),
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

fn run_auto(
    options: &Options,
    state: &RuntimeState,
) -> Result<(), Box<dyn Error>> {
    let wakeup = SignalWakeup::install()?;

    let _daemon_lock = match state.try_daemon_lock()? {
        Some(lock) => lock,
        None => {
            log("another automatic-control process is already running");
            return Ok(());
        }
    };

    if options.once {
        return control::auto_once(state, options.dry_run);
    }

    log(format!(
        "automatic mode started: interval={}s, brightness range={}..{}%",
        options.interval.as_secs(),
        autobl::backlight::MIN_BRIGHTNESS_PERCENT,
        autobl::backlight::MAX_BRIGHTNESS_PERCENT,
    ));
    log(format!(
        "runtime state directory: {}",
        state.directory().display()
    ));

    loop {
        if let Err(error) = control::auto_once(state, options.dry_run) {
            log(format!("automatic adjustment failed: {error}"));
        }
        if wakeup.wait(options.interval)? {
            log("received SIGUSR1; checking ambient light immediately");
        }
    }
}

fn set_brightness(
    state: &RuntimeState,
    percent: u32,
    dry_run: bool,
) -> Result<(), Box<dyn Error>> {
    let backlight = Backlight::discover()?;
    let target_raw = backlight.raw_for_percent(percent as u64);
    let target = backlight.percent_for_raw(target_raw);

    if dry_run {
        log(format!("dry-run: would set brightness to {target}%"));
        return Ok(());
    }

    let _adjustment_guard = state.lock_adjustment()?;
    let written_raw = backlight.set_raw(target_raw)?;
    let written = backlight.percent_for_raw(written_raw);
    suppress_auto(state, SystemTime::now())?;
    log(format!(
        "set brightness to {written}% (raw {written_raw}/{})",
        backlight.max_raw()
    ));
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
    let current = backlight.percent_for_raw(current_raw);
    let target = backlight.percent_for_raw(target_raw);
    let action = if increase { "increase" } else { "decrease" };

    if dry_run {
        log(format!(
            "dry-run: would {action} brightness from {current}% to {target}%"
        ));
        return Ok(());
    }

    let written_raw = backlight.set_raw(target_raw)?;
    let written = backlight.percent_for_raw(written_raw);
    suppress_auto(state, SystemTime::now())?;
    drop(adjustment_guard);
    log(format!(
        "{action} brightness from {current}% to {written}% (raw \
         {written_raw}/{})",
        backlight.max_raw()
    ));
    Ok(())
}

fn suppress_auto(
    state: &RuntimeState,
    now: SystemTime,
) -> Result<(), Box<dyn Error>> {
    state.mark_manual_adjustment(now)?;
    log(format!(
        "automatic adjustment suppressed for {} minutes",
        MANUAL_SUPPRESSION.as_secs() / 60
    ));
    Ok(())
}

fn print_current() -> Result<(), Box<dyn Error>> {
    let backlight = Backlight::discover()?;
    println!("{}", backlight.current_percent()?);
    Ok(())
}
