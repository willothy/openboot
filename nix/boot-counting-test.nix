# Boot counting (https://systemd.io/AUTOMATIC_BOOT_ASSESSMENT/) and @saved,
# on lanzaboote's test image like lanzaboote-test.nix. Every UKI starts with two
# tries. The "bad" specialisation never reaches boot-complete.target, so after
# two tries openboot must fall back to the base generation, which
# systemd-bless-boot then marks good.
{ self, pkgs, lanzaboote }:
pkgs.testers.runNixOSTest {
  name = "openboot-boot-counting";
  globalTimeout = 20 * 60;

  nodes.machine = { config, ... }: {
    imports = [
      lanzaboote.nixosModules.lanzaboote
      "${lanzaboote}/nix/tests/lanzaboote/common/lanzaboote.nix"
      self.nixosModules.default
    ];
    lanzabooteTest.persistentRoot = true;
    boot.lanzaboote.bootCounting.initialTries = 2;
    boot.loader.openboot = {
      enable = true;
      settings.log = true;
    };
    system.extraDependencies = [ config.system.build.installBootLoader ];

    systemd.targets.boot-complete.after = [ "multi-user.target" ];
    specialisation.bad.configuration = {
      systemd.services.failing = {
        script = "exit 1";
        requiredBy = [ "boot-complete.target" ];
        before = [ "boot-complete.target" ];
        serviceConfig.Type = "oneshot";
      };
    };
    specialisation.alt.configuration = { };
  };

  testScript =
    { nodes, ... }:
    let
      toplevel = nodes.machine.system.build.toplevel;
      special = name: nodes.machine.specialisation.${name}.configuration.system.build.toplevel;
    in
    (import "${lanzaboote}/nix/tests/lanzaboote/common/image-helper.nix" { inherit (nodes) machine; })
    + ''
      import re

      systems = {"base": "${toplevel}", "bad": "${special "bad"}", "alt": "${special "alt"}"}
      efivars = "/sys/firmware/efi/efivars"
      loader = "4a67b082-0a4c-41cf-b6c7-440b29bb8c4f"

      def booted(name):
          current = machine.succeed("readlink -f /run/current-system").strip()
          assert current == systems[name], f"booted {current}, expected {name}"

      def counter(name):
          """The +LEFT-DONE suffix of a UKI, or None once blessed."""
          infix = "" if name == "base" else f"-specialisation-{name}"
          files = machine.succeed("ls /boot/EFI/Linux").split()
          pattern = rf"nixos-generation-1{infix}-[0-9a-z]{{52}}(\+\d+(-\d+)?)?\.efi"
          [f] = [f for f in files if re.fullmatch(pattern, f)]
          m = re.search(r"\+(\d+)(?:-(\d+))?\.efi$", f)
          return (int(m[1]), int(m[2] or 0)) if m else None

      def variable(name):
          path = f"{efivars}/{name}-{loader}"
          return machine.succeed(f"tail -c +5 {path} | tr -d '\\0'").strip()

      def reboot():
          machine.reboot()
          machine.wait_for_unit("multi-user.target")

      machine.wait_for_unit("multi-user.target")
      machine.succeed("${nodes.machine.system.build.installBootLoader} /run/current-system >&2")
      print(machine.succeed("ls /boot/EFI/Linux"))
      bad_start = counter("bad")
      assert bad_start == (2, 0), bad_start
      # systemd-boot booted and possibly already blessed the base generation.
      base_start = counter("base")

      machine.succeed("bootctl set-default 'nixos-generation-1-specialisation-bad-*'")
      reboot()
      status = machine.succeed("bootctl status 2>&1")
      print(status)
      assert "Product: openboot" in status, status
      assert "✓ Boot counting" in status, status
      assert "✓ Support @saved pseudo-entry" in status, status
      booted("bad")
      assert counter("bad") == (1, 1), counter("bad")
      assert "specialisation-bad" in variable("LoaderBootCountPath")

      reboot()
      booted("bad")
      assert counter("bad") == (0, 2), counter("bad")

      # Out of tries: still the default, but openboot falls back to the base generation.
      reboot()
      booted("base")
      assert counter("bad") == (0, 2), counter("bad")
      if base_start is not None:
          machine.wait_for_unit("systemd-bless-boot.service")
      assert counter("base") is None, counter("base")
      boot_log = machine.succeed("cat /boot/EFI/openboot/openboot.log")
      assert "failed to boot; defaulting to nixos-generation-1-" in boot_log, boot_log

      # @saved boots whatever booted last, including a one-shot choice.
      machine.succeed("bootctl set-default @saved")
      machine.succeed("bootctl set-oneshot 'nixos-generation-1-specialisation-alt-*'")
      reboot()
      booted("alt")
      assert "specialisation-alt" in variable("LoaderEntryLastBooted")
      reboot()
      booted("alt")
    '';
}
