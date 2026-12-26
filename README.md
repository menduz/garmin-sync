# garmin-sync

Pulls the files of a Garmin watch (a fenix) into a directory each time the
watch is connected on USB, deduplicates them, and puts their data into a
SQLite database: the activities and their samples, and every other message
of the watch (sleep, stress, SpO2, heart rate, HRV, steps, ...), each once.
A notification shows the progress and the result.

    garmin-sync [DEST]
    garmin-sync --from DIR [DEST]
    garmin-sync --process [DEST]

`DEST` is `~/Documents/garmin` by default. With `--from DIR`, the storage of
the watch is already at `DIR` (a mount by hand): no device is searched. With
`--process`, only the FIT files that are in `DEST` go into the database.

## What it does

`DEST` is a mirror of the storage of the watch (the `GARMIN/` tree):

- a file that is in `DEST` with the size and the time of the file on the
  watch is not copied again (a window of 2 s: FAT);
- a file with the size and an other time is compared: the same content gets
  the time of the watch, an other content is copied again;
- a file that the watch changed (the monitoring file of the day grows) is
  copied again, through a temporary file beside it;
- a file that the watch deleted stays in `DEST`;
- then the files with the same content under two names become one file with
  two names (hard links); the older file stays the original.

Nothing is written to the watch.

Then the FIT files of `DEST` go into `DEST/garmin.sqlite`, each once: a file
with the size and the time of its row is done; a file with the content of a
decoded file (an other name of it) gets a row and no decoding. The data is
deduplicated by what it is, not by the file it came from:

- `activities`: one row for each session message, keyed by the serial of
  the device and the start time. The same activity in two files (saved
  again by the watch) is one row, updated by the later file. Columns: the
  sport, the times, the distance, the calories, the ascent and descent, the
  average and maximum speed, heart rate, cadence and power, and `extra`,
  the other fields of the message as JSON.
- `samples`: one row for each record message, keyed by the serial of the
  device and the timestamp: the data of a moment is stored once, whatever
  the number of files that have it. Columns: the activity, the position in
  degrees, the distance, the altitude, the speed, the heart rate, the
  cadence, the power, the temperature, and `extra`.
- `messages`: every other message of every file (the records are the
  samples), keyed by the serial of the device, the kind of the message, its
  time and a digest of its content: the same data in two files is one row.
  `kind` is the name of the message in the Garmin profile (`sleep_level`,
  `stress_level`, `monitoring`, ...) or its number when the profile does not
  know it; `fields` is a JSON object with the fields of the message, the
  times as Unix seconds. A monitoring message that has only the low 16 bits
  of its time (`timestamp_16`) gets the full time from the last full time of
  the file, as the FIT SDK does.
- `files`: each FIT file with its hash, what the file is (`file_id`) and the
  error of fitparser when it refused the file.

Views read the health data out of `messages`, one row per measure, with
`serial`, `timestamp` and `file_id`:

| view                 | message              | columns                                                                 |
| -------------------- | -------------------- | ----------------------------------------------------------------------- |
| `sleep_levels`       | `sleep_level`        | `level` (awake, light, deep, rem, unmeasurable)                         |
| `sleep`              | `sleep_assessment`   | the scores of a night: overall, quality, recovery, duration, deep, light, rem, awake time, awakenings, restlessness, interruptions, `average_stress` |
| `stress`             | `stress_level`       | `level` (0 to 100; negative: off wrist, motion, no data)                |
| `spo2`               | `spo2_data`          | `spo2`, `confidence`, `mode`                                            |
| `respiration`        | `respiration_rate`   | `rate` (breaths per minute)                                             |
| `hrv`                | `hrv_value`          | `rmssd` (5 min)                                                         |
| `hrv_status`         | `hrv_status_summary` | `weekly_average`, `last_night_average`, `last_night_5_min_high`, the baseline, `status` |
| `heart_rate`         | `monitoring`         | `bpm`                                                                   |
| `steps`              | `monitoring`         | `steps`, `activity_type`, `intensity`, `active_calories`, `distance`, `duration_min` |
| `resting_heart_rate` | `monitoring_hr_data` | `resting_heart_rate`, `current_day_resting_heart_rate`                  |
| `body_battery`       | `hsa_body_battery_data` | `level`, `charged`, `uncharged`                                      |
| `skin_temperature`   | `skin_temp_overnight` | `nightly_value`, `average_deviation`, `average_7_day_deviation`        |
| `vo2max`             | `max_met_data`       | `vo2_max`, `sport`, `sub_sport`                                         |

A kind of message without a view is in `messages` all the same:
`select kind, count(*) from messages group by kind` shows what the watch
writes, and `json_extract(fields, '$.name')` reads a field. Times are Unix
seconds, distances m, speeds m/s. A file that fitparser refuses (cut by a
disconnection, not FIT) is noted and the others go on. A database of the
version before (without `messages`) decodes all its files again once.

Two kinds of watch:

- **mass storage** (fenix 6 and before): the watch is a USB disk. The
  session mounts it (udiskie, a file manager); when nothing has mounted it
  after 5 s, garmin-sync mounts it through udisks and unmounts it after the
  copy;
- **MTP** (fenix 7 and after): garmin-sync talks to the watch through
  libmtp: one request for the list of each folder (the name, the size and
  the time of each file), then a download for each file that is new or
  changed. Nothing else is read from the watch.

## NixOS

The flake has the module `nixosModules.default`:

```nix
services.garmin-sync = {
  enable = true;
  directory = "%h/Documents/garmin"; # the default; %h is the home directory
  user = "alice"; # may mount through udisks from the service, without a password
};
```

The module installs the udev rule `70-garmin-sync.rules`: a USB device of
Garmin (vendor `091e`) gets the tag `uaccess` (the user of the seat can open
it: MTP needs this) and the property `SYSTEMD_USER_WANTS=garmin-sync.service`,
so the service manager of the user starts the user service `garmin-sync`
when the watch is connected. `journalctl --user -u garmin-sync` shows its
messages.

A watch in mass storage mode needs `services.udisks2.enable` when the
session does not mount removable disks by itself.

## Development

`cargo test` runs the tests (`nix develop` gives cargo, SQLite, libmtp and
pkg-config). `nix build` builds the package (the build runs the tests too).
`nix build .#checks.x86_64-linux.module` runs the module in a virtual
machine. `tests/fixtures/` has three FIT files of the
[fitparser](https://github.com/stadelmanma/fitparse-rs) project (MIT): a
ride of a fenix 5, the activity of the FIT SDK and a monitoring file.
`cargo run --example dump FILE` prints the kinds of messages of a FIT file
and their fields.

## License

GPL-3.0-only, see [LICENSE](LICENSE). The FIT files in `tests/fixtures/`
come from fitparser and stay under its MIT license.
