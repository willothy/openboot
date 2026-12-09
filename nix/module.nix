{ self }:
{ config, lib, pkgs, ... }:
let
  inherit (lib) mkOption mkEnableOption mkIf mkMerge mkDefault types;

  cfg = config.boot.loader.openboot;
  efi = config.boot.loader.efi;
  lanzaboote = config.boot.lanzaboote or { enable = false; };
  withLanzaboote = lanzaboote.enable or false;
  system = pkgs.stdenv.hostPlatform.system;

  toml = pkgs.formats.toml { };
  configFile = toml.generate "openboot.toml" cfg.settings;
  extraFiles = pkgs.linkFarm "openboot-extra-files" (
    lib.mapAttrsToList (name: path: { inherit name path; }) cfg.extraFiles
  );

  args = [
    "--esp" efi.efiSysMountPoint
    "--efi" "${cfg.package}/${cfg.package.efi}"
    "--arch" cfg.package.suffix
    "--config" "${configFile}"
  ]
  ++ lib.optionals (cfg.extraFiles != { }) [ "--extra-files" "${extraFiles}" ]
  ++ lib.optionals cfg.secureBoot.enable [ "--sign" cfg.secureBoot.privateKeyFile cfg.secureBoot.publicKeyFile ]
  ++ lib.optionals cfg.efiInstallAsRemovable [ "--removable" ]
  ++ lib.optionals efi.canTouchEfiVariables [ "--nvram" ]
  ++ lib.optionals (!withLanzaboote) (
    [ "--entries" "--sort-key" cfg.sortKey ]
    ++ lib.optionals (cfg.configurationLimit != null) [ "--limit" (toString cfg.configurationLimit) ]
  );

  installer = pkgs.writeShellScript "install-openboot" ''
    set -euo pipefail
    ${lib.optionalString withLanzaboote ''
      # lanzaboote builds and signs a UKI per generation; openboot finds them in \EFI\Linux.
      ${config.boot.loader.external.installHook} "$@"
    ''}
    exec ${lib.getExe cfg.installer} ${lib.escapeShellArgs args} ${lib.optionalString (!withLanzaboote) "/nix/var/nix/profiles/system-*-link"}
  '';
in
{
  options.boot.loader.openboot = {
    enable = mkEnableOption "the openboot boot manager";

    package = mkOption {
      type = types.package;
      default = self.packages.${system}.openboot;
      defaultText = lib.literalExpression "openboot.packages.\${system}.openboot";
      description = "The openboot EFI application.";
    };

    installer = mkOption {
      type = types.package;
      default = self.packages.${system}.openboot-install;
      defaultText = lib.literalExpression "openboot.packages.\${system}.openboot-install";
      description = "The tool that installs openboot and boot entries to the ESP.";
    };

    settings = mkOption {
      type = toml.type;
      default = { };
      example = lib.literalExpression ''
        {
          display.accent = "#cba6f7";
          display.background = "background.png";
          scan.hide = [ "Windows" ];
        }
      '';
      description = ''
        Contents of `openboot.toml`. See `examples/openboot.toml` in the
        openboot repository for every key. `timeout` defaults to
        {option}`boot.loader.timeout`.
      '';
    };

    extraFiles = mkOption {
      type = types.attrsOf types.path;
      default = { };
      example = lib.literalExpression ''
        {
          "background.png" = ./background.png;
          icons = "''${catppuccin-refind}/assets/mocha/icons";
        }
      '';
      description = ''
        Files and directories copied next to openboot on the ESP, such as
        icons (a rEFInd theme's icon directory works) or a background image.
      '';
    };

    configurationLimit = mkOption {
      type = types.nullOr types.ints.positive;
      default = null;
      example = 50;
      description = ''
        Maximum number of generations to keep boot entries for. Ignored with
        lanzaboote, which has its own {option}`boot.lanzaboote.configurationLimit`.
      '';
    };

    sortKey = mkOption {
      type = types.str;
      default = "nixos";
      description = "BLS sort-key of the generated entries; entries sharing one are grouped into a single tile.";
    };

    efiInstallAsRemovable = mkOption {
      type = types.bool;
      default = !efi.canTouchEfiVariables;
      defaultText = lib.literalExpression "!config.boot.loader.efi.canTouchEfiVariables";
      description = ''
        Also install openboot as the removable-media fallback loader
        (`\EFI\BOOT\BOOTX64.EFI`), for firmware that ignores boot options or
        when EFI variables can't be written.
      '';
    };

    secureBoot = {
      enable = mkOption {
        type = types.bool;
        default = withLanzaboote;
        defaultText = lib.literalExpression "config.boot.lanzaboote.enable";
        description = "Sign openboot (and, without lanzaboote, the kernels) with sbsign.";
      };
      privateKeyFile = mkOption {
        type = types.str;
        default = if withLanzaboote then toString lanzaboote.privateKeyFile else "/var/lib/sbctl/keys/db/db.key";
        defaultText = lib.literalExpression "config.boot.lanzaboote.privateKeyFile, or sbctl's db key";
        description = "Private key used to sign openboot.";
      };
      publicKeyFile = mkOption {
        type = types.str;
        default = if withLanzaboote then toString lanzaboote.publicKeyFile else "/var/lib/sbctl/keys/db/db.pem";
        defaultText = lib.literalExpression "config.boot.lanzaboote.publicKeyFile, or sbctl's db certificate";
        description = "Certificate matching {option}`boot.loader.openboot.secureBoot.privateKeyFile`.";
      };
    };
  };

  config = mkIf cfg.enable (mkMerge [
    {
      assertions = [
        {
          assertion = pkgs.stdenv.hostPlatform.isEfi;
          message = "openboot requires a UEFI platform (x86_64 or aarch64).";
        }
        {
          assertion = !config.boot.loader.systemd-boot.enable && !config.boot.loader.grub.enable;
          message = "Disable boot.loader.systemd-boot and boot.loader.grub to use openboot.";
        }
      ];

      boot.loader.openboot.settings = {
        # NixOS: null waits for a choice and 0 skips the menu; openboot: 0 waits and -1 skips it.
        timeout = mkDefault (
          if config.boot.loader.timeout == null then 0
          else if config.boot.loader.timeout == 0 then -1
          else config.boot.loader.timeout
        );
        default = mkDefault "last";
        # lanzaboote also installs systemd-boot; openboot boots the UKIs directly.
        scan.hide = mkIf withLanzaboote (mkDefault [ "\\EFI\\systemd\\" ]);
      };

      boot.loader.grub.enable = mkDefault false;
    }

    (mkIf (!withLanzaboote) {
      system.boot.loader.id = "openboot";
      boot.loader.supportsInitrdSecrets = true;
      system.build.installBootLoader = installer;
    })

    (mkIf withLanzaboote {
      system.build.installBootLoader = lib.mkForce installer;
    })
  ]);
}
