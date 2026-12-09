# Boots a NixOS VM through openboot: the image is built with openboot-install,
# OVMF starts openboot, and openboot boots the generation's BLS entry.
{ self, pkgs }:
pkgs.testers.runNixOSTest {
  name = "openboot";
  nodes.machine = { pkgs, ... }: {
    imports = [ self.nixosModules.default ];
    virtualisation.useBootLoader = true;
    virtualisation.useEFIBoot = true;
    boot.loader.openboot.enable = true;
    boot.loader.efi.canTouchEfiVariables = true;
    boot.loader.timeout = 1;
    boot.loader.openboot.settings.log = true;
    environment.systemPackages = [ pkgs.efibootmgr ];
    specialisation.alt.configuration.environment.etc."openboot-alt".text = "alt";
  };
  testScript = ''
    machine.start()
    machine.wait_for_unit("multi-user.target")

    machine.succeed("test -f /boot/EFI/openboot/openbootx64.efi")
    machine.succeed("grep -q '^timeout = 1' /boot/EFI/openboot/openboot.toml")
    entry = machine.succeed("cat /boot/loader/entries/nixos-generation-1.conf")
    assert "sort-key nixos" in entry, entry
    assert "title NixOS (Generation 1 " in entry, entry

    # openboot wrote its log before booting, so it was the boot manager that started this kernel.
    boot_log = machine.succeed("cat /boot/EFI/openboot/openboot.log")
    assert "booting NixOS" in boot_log, boot_log
    machine.succeed("grep -q 'init=' /proc/cmdline")

    # The Boot Loader Interface: bootctl sees openboot, the ESP and the entry it booted.
    status = machine.succeed("bootctl status 2>&1")
    assert "openboot 0.1.0" in status, status
    machine.succeed("bootctl status 2>&1 | grep -q 'Current Entry: nixos-generation-1.conf'")
    machine.succeed("bootctl list 2>&1 | grep -q nixos-generation-1-specialisation-alt.conf")
    machine.fail("test -e /etc/openboot-alt")

    # A one-shot entry chosen from Linux boots once, then the default returns.
    machine.succeed("bootctl set-oneshot nixos-generation-1-specialisation-alt.conf")
    machine.shutdown()
    machine.start()
    machine.wait_for_unit("multi-user.target")
    machine.succeed("test -e /etc/openboot-alt")
    machine.succeed("bootctl status 2>&1 | grep -q 'Current Entry: nixos-generation-1-specialisation-alt.conf'")
    machine.shutdown()
    machine.start()
    machine.wait_for_unit("multi-user.target")
    machine.fail("test -e /etc/openboot-alt")
  '';
}
