pub mod ambient;
pub mod backlight;
pub mod cli;
pub mod control;
pub mod lid;
pub mod logind;
pub mod signal;
pub mod state;

use std::fmt::Display;

/// Log a message to stderr. This keeps stdout usable for commands such as
/// `autobl c`.
pub fn log(message: impl Display) {
    eprintln!("autobl: {message}");
}
