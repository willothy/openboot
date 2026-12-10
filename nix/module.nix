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

  splashSize =
    if cfg.plymouth.resolution != null then cfg.plymouth.resolution
    else cfg.settings.display.resolution or null;
  keepFirmwareFramebuffer = cfg.plymouth.simpledrm && cfg.plymouth.keepFirmwareFramebuffer;

  splashTheme = pkgs.runCommand "openboot-plymouth-theme" { } ''
    ${lib.getExe cfg.plymouth.package} \
      --out $out/share/plymouth/themes/openboot \
      --config ${configFile} \
      ${lib.optionalString (cfg.extraFiles != { }) "--dir ${extraFiles}"} \
      --size ${lib.escapeShellArg splashSize} \
      --title ${lib.escapeShellArg cfg.plymouth.title} \
      --os nixos
  '';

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

    plymouth = {
      enable = mkEnableOption ''
        a Plymouth theme that carries on from openboot's loading screen, so
        the boot looks like one continuous screen with one progress bar.
        openboot leaves its last frame up instead of fading to black, and the
        theme starts on exactly that frame
      '';

      package = mkOption {
        type = types.package;
        default = self.packages.${system}.openboot-splash;
        defaultText = lib.literalExpression "openboot.packages.\${system}.openboot-splash";
        description = "The tool that renders the theme.";
      };

      resolution = mkOption {
        type = types.nullOr (types.strMatching "[0-9]+x[0-9]+");
        default = null;
        example = "2560x1440";
        description = ''
          The screen's resolution, which the theme is drawn at so it matches
          openboot pixel for pixel. Defaults to
          {option}`boot.loader.openboot.settings.display.resolution`, which
          must then be one.
        '';
      };

      title = mkOption {
        type = types.str;
        default = config.system.nixos.distroName;
        defaultText = lib.literalExpression "config.system.nixos.distroName";
        description = "The title of the boot menu's NixOS tile, shown as \"Starting <title>\".";
      };

      simpledrm = mkOption {
        type = types.bool;
        default = true;
        description = ''
          Start Plymouth on the firmware's framebuffer, before the GPU's
          driver loads, so the bar keeps moving while it does.
        '';
      };

      keepFirmwareFramebuffer = mkOption {
        type = types.bool;
        default = false;
        description = ''
          Patch Plymouth to stay on the firmware's framebuffer for as long as
          the GPU driver leaves it in place, rather than switching to the
          driver and blanking the screen with a modeset, and hide that
          framebuffer from compositors so it doesn't show up as a second
          monitor. Only useful with a driver that leaves it in place, such as
          nvidia with `nvidia-drm.fbdev=0`.
        '';
      };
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

    (mkIf cfg.plymouth.enable {
      assertions = [
        {
          assertion = splashSize != null && builtins.match "[0-9]+x[0-9]+" splashSize != null;
          message = "boot.loader.openboot.plymouth needs the screen's resolution: set boot.loader.openboot.plymouth.resolution or settings.display.resolution to WIDTHxHEIGHT.";
        }
      ];
      boot.loader.openboot.settings.display.splash = true;
      boot.plymouth = {
        enable = true;
        package = mkIf keepFirmwareFramebuffer (
          lib.mkDefault (
            pkgs.plymouth.overrideAttrs (old: {
              patches = (old.patches or [ ]) ++ [ ./plymouth-keep-simpledrm.patch ];
            })
          )
        );
        theme = "openboot";
        themePackages = [ splashTheme ];
        extraConfig = ''
          DeviceScale=1
          ${lib.optionalString cfg.plymouth.simpledrm "UseSimpledrm=1"}
          ${lib.optionalString keepFirmwareFramebuffer "KeepSimpledrm=1"}
        '';
      };
      # Leave the last frame up until the display manager draws over it.
      systemd.services.plymouth-quit.serviceConfig.ExecStart = [
        ""
        "${config.boot.plymouth.package}/bin/plymouth quit --retain-splash"
      ];
      # Taking the lingering simpledrm off seat0 hides it from compositors and
      # logind; Plymouth ignores seats.
      services.udev.packages = mkIf keepFirmwareFramebuffer [
        (pkgs.writeTextDir "lib/udev/rules.d/72-openboot-simpledrm.rules" ''
          SUBSYSTEM=="drm", KERNEL=="card[0-9]*", KERNELS=="simple-framebuffer.0", TAG-="seat", TAG-="master-of-seat", ENV{ID_SEAT}="openboot-splash"
        '')
      ];
    })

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
