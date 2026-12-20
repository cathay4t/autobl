# autobl

Automatic ambient-light control and manual brightness control.

## Behavior

- Reads the IIO sensor named `als`.
- Treats a reported illuminance scale of `0.1` as `1.0`. The kernel HID
  descriptor on this laptop has a known scale bug.
- Maps illuminance with the same quadratic curve as `auto_bl`.
- Rounds automatic targets to 10% steps to reduce flicker.
- Hardcodes the allowed screen brightness range to 20% through 80%.
- Turns the keyboard backlight on to its lowest non-zero level at 20 lux or
  below, and off at 50 lux or above. The gap between those thresholds forms a
  hysteresis band that prevents flicker.
- Leaves a non-zero keyboard-backlight level alone in the dark, so a manually
  selected medium or high level is not overwritten.
- Detects keyboard-backlight changes made outside autobl (for example with the
  ASUS Fn keys) and leaves the keyboard backlight alone for 30 minutes.
- Skips keyboard-backlight control on systems without a `kbd_backlight` LED.
- Checks every 10 seconds, but at those checks only changes brightness when
  the target differs by at least 40 percentage points. For example, a change
  from 20% to 60% is applied immediately.
- Every 60 seconds, also applies smaller changes when the target differs by
  at least 10 percentage points.
- Runs silently: automatic mode writes no periodic status logs.
- Caches device discovery and sensor calibration to keep periodic checks
  cheap.
- Handles `SIGUSR1` by running an immediate normal-threshold check without
  waiting for the next timer tick.
- Does nothing automatically while the laptop lid is closed.
- Suppresses automatic control for 30 minutes after a manual adjustment.
- Uses `/sys/class/backlight/amdgpu_bl1`, falling back to
  `/sys/class/backlight/intel_backlight`.
- Uses `/sys/class/leds/asus::kbd_backlight` for the keyboard backlight, with a
  fallback to the first LED whose name contains `kbd_backlight`.
- Uses systemd-logind `Session.SetBrightness` over D-Bus for both the
  `backlight` and `leds` subsystems.

## Build

```sh
cargo build --release
```

Install the binary if desired:

```sh
install -m 0755 target/release/autobl ~/bin/autobl
```

## Usage

Run the automatic-control daemon:

```sh
autobl
```

Manual commands:

```sh
autobl s 75        # set brightness to 75%
autobl up 5        # add 5% of the full range
autobl down 5      # subtract 5% of the full range
autobl c           # print current brightness percentage
```

Every manual command clamps the final screen value to 20..80% and suppresses
automatic screen and keyboard changes for 30 minutes. Manual values do not need
to be on a 10% step.

Useful one-shot and test options:

```sh
autobl --once --dry-run
autobl --dry-run s 75
autobl --dry-run up 5
```

`--once` performs one automatic check using the normal 10% threshold and
exits. `--dry-run` prevents brightness writes and produces no status output.

To trigger an immediate ambient-light check in the running daemon:

```sh
kill -USR1 "$(pidof autobl)"
```

The normal lid, suppression, and change-threshold rules still apply.

## Runtime state

The daemon and manual commands share lock and suppression state under
`$XDG_RUNTIME_DIR/autobl`. If `XDG_RUNTIME_DIR` is unset, the fallback is
`/tmp/autobl-<uid>`. Run the daemon and manual commands as the same user so
they use the same state directory.

Brightness changes use the per-session logind D-Bus method and therefore do
not require `sudo` or a privileged udev rule. The automatic daemon must run as
the logged-in user in an active logind session.
