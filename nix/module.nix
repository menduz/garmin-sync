{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (lib)
    getExe
    literalExpression
    mkEnableOption
    mkIf
    mkOption
    types
    ;

  cfg = config.services.garmin-sync;
in
{
  options.services.garmin-sync = {
    enable = mkEnableOption ''
      garmin-sync: when a Garmin watch is connected on USB, the user service
      garmin-sync pulls its files into a directory and deduplicates them
    '';

    package = mkOption {
      type = types.package;
      default = pkgs.callPackage ./package.nix { };
      defaultText = literalExpression "pkgs.callPackage ./package.nix { }";
      description = "The garmin-sync package.";
    };

    directory = mkOption {
      type = types.str;
      default = "%h/Documents/garmin";
      description = ''
        The directory that gets the files of the watch. The specifiers of
        systemd work: `%h` is the home directory of the user.
      '';
    };

    user = mkOption {
      type = types.nullOr types.str;
      default = null;
      example = "alice";
      description = ''
        The user whose garmin-sync service may mount a watch in mass storage
        mode through udisks without a password. The service has no session,
        so polkit does not see an active user: without this rule, the mount
        asks for the password of an administrator, and the service has nobody
        to ask. Not needed when the session mounts removable disks by itself
        (udiskie): the service waits for that mount first.
      '';
    };
  };

  config = mkIf cfg.enable {
    environment.systemPackages = [ cfg.package ];

    # Vendor 091e is Garmin. uaccess: the user of the seat can open the
    # device, which MTP needs (the file 70-garmin-sync sorts before
    # 73-seat-late, which applies the tag). systemd and SYSTEMD_USER_WANTS:
    # the service manager of the user gets a device unit and starts
    # garmin-sync with it. No ACTION: the tags stay on a change event.
    services.udev.packages = [
      (pkgs.writeTextFile {
        name = "garmin-sync-udev-rules";
        destination = "/etc/udev/rules.d/70-garmin-sync.rules";
        text = ''
          SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device", ATTR{idVendor}=="091e", TAG+="uaccess", TAG+="systemd", ENV{SYSTEMD_USER_WANTS}+="garmin-sync.service"
        '';
      })
    ];

    systemd.user.services.garmin-sync = {
      description = "Pull the files of the Garmin on USB into ${cfg.directory}";
      serviceConfig = {
        Type = "oneshot";
        ExecStart = "${getExe cfg.package} \"${cfg.directory}\"";
        # MTP gives some files each second: the first copy of a full watch
        # takes minutes.
        TimeoutStartSec = "30min";
      };
    };

    security.polkit.extraConfig = mkIf (cfg.user != null) ''
      // garmin-sync: the user service of ${cfg.user} mounts a Garmin watch
      // through udisks.
      polkit.addRule(function (action, subject) {
        if ((action.id == "org.freedesktop.udisks2.filesystem-mount" ||
             action.id == "org.freedesktop.udisks2.filesystem-mount-other-seat") &&
            subject.user == "${cfg.user}") {
          return polkit.Result.YES;
        }
      });
    '';
  };
}
