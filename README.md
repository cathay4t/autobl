# autobl

Automatic ambient-light control and manual brightness control.

## Behavior

- Reads the IIO sensor named `als`.
- Treats a reported illuminance scale of `0.1` as `1.0`. The kernel HID
  descriptor on this laptop has a known scale bug.
- Maps illuminance with the same quadratic curve as `auto_bl`.
- Rounds automatic targets to 10% steps to reduce flicker.
- Hardcodes the allowed screen brightness range to 20% through 80%.
- Checks the ambient light every 5 minutes by default.
- Handles `SIGUSR1` by running an immediate ambient-light check without
  waiting for the next interval.
- Does nothing automatically while the laptop lid is closed.
- Suppresses automatic control for 30 minutes after a manual adjustment.
- Uses `/sys/class/backlight/amdgpu_bl1`, falling back to
  `/sys/class/backlight/intel_backlight`.
- Uses systemd-logind `Session.SetBrightness` over D-Bus.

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

Every manual command clamps the final value to 20..80% and suppresses
automatic changes for 30 minutes. Manual values do not need to be on a 10%
step.

Useful one-shot and test options:

```sh
autobl --once --dry-run
autobl --dry-run s 75
autobl --dry-run up 5
autobl --interval 60
```

`--once` performs one automatic adjustment and exits. `--interval` changes
the automatic check interval from its default of 300 seconds.

To trigger an immediate ambient-light check in the running daemon:

```sh
kill -USR1 "$(pidof autobl)"
```

The normal lid, suppression, and deadband rules still apply.

## Runtime state

The daemon and manual commands share lock and suppression state under
`$XDG_RUNTIME_DIR/autobl`. If `XDG_RUNTIME_DIR` is unset, the fallback is
`/tmp/autobl-<uid>`. Run the daemon and manual commands as the same user so
they use the same state directory.

Brightness changes use the per-session logind D-Bus method and therefore do
not require `sudo`. The automatic daemon must run as the logged-in user in an
active logind session.
