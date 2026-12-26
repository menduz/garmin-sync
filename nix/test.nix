# The module in a virtual machine: the udev rule is installed, the user
# service runs without a device, and a copy from a directory works twice.
{ module }:
{ pkgs, ... }:
{
  name = "garmin-sync";

  nodes.machine = {
    imports = [ module ];
    services.garmin-sync = {
      enable = true;
      user = "alice";
    };
    services.udisks2.enable = true;
    security.polkit.enable = true;
    users.users.alice = {
      isNormalUser = true;
      uid = 1000;
      linger = true;
    };
  };

  testScript = ''
    machine.wait_for_unit("multi-user.target")

    with subtest("the udev rule"):
        rule = machine.succeed("cat /etc/udev/rules.d/70-garmin-sync.rules")
        assert 'ATTR{idVendor}=="091e"' in rule, rule
        assert 'ENV{SYSTEMD_USER_WANTS}+="garmin-sync.service"' in rule, rule

    with subtest("the polkit rule"):
        machine.succeed("grep -q 'subject.user == \"alice\"' /etc/polkit-1/rules.d/*.rules")

    with subtest("the user service runs without a device"):
        machine.wait_for_unit("user@1000.service")
        machine.succeed("systemctl --user -M alice@ start garmin-sync.service")
        machine.wait_until_succeeds(
            "journalctl _SYSTEMD_USER_UNIT=garmin-sync.service | grep -q 'no Garmin device on USB'"
        )

    with subtest("a copy from a directory, twice"):
        machine.succeed(
            "mkdir -p /tmp/watch/GARMIN/Activity",
            "echo one > /tmp/watch/GARMIN/Activity/1.fit",
            "cp -p /tmp/watch/GARMIN/Activity/1.fit /tmp/watch/GARMIN/Activity/2.fit",
            "echo two > /tmp/watch/GARMIN/Activity/3.fit",
            "chmod -R a+rX /tmp/watch",
        )
        out = machine.succeed(
            "su - alice -c 'garmin-sync --from /tmp/watch /home/alice/Documents/garmin' 2>&1"
        )
        assert "3 new, 0 updated, 1 duplicates linked" in out, out
        out = machine.succeed(
            "su - alice -c 'garmin-sync --from /tmp/watch /home/alice/Documents/garmin' 2>&1"
        )
        assert "0 new, 0 updated, 0 duplicates linked" in out, out
        machine.succeed("test $(stat -c %h /home/alice/Documents/garmin/GARMIN/Activity/1.fit) = 2")
        machine.succeed("test $(stat -c %U /home/alice/Documents/garmin/GARMIN/Activity/1.fit) = alice")
  '';
}
