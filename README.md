# garmin-sync

Pulls the files of a Garmin watch (a fenix) into a directory each time the
watch is connected on USB, and deduplicates them. A notification shows the
progress and the result.

    garmin-sync [DEST]
    garmin-sync --from DIR [DEST]

`DEST` is `~/Documents/garmin` by default. With `--from DIR`, the storage of
the watch is already at `DIR` (a mount by hand): no device is searched.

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

Two kinds of watch:

- **mass storage** (fenix 6 and before): the watch is a USB disk. The
  session mounts it (udiskie, a file manager); when nothing has mounted it
  after 5 s, garmin-sync mounts it through udisks and unmounts it after the
  copy;
- **MTP** (fenix 7 and after): garmin-sync mounts the watch with
  [jmtpfs](https://github.com/JasonFerrara/jmtpfs), read only, in
  `$XDG_RUNTIME_DIR/garmin-sync/mtp`.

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

`cargo test` runs the tests. `nix build` builds the package (the build runs
the tests too). `nix build .#checks.x86_64-linux.module` runs the module in
a virtual machine.
