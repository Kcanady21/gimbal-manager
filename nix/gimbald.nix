# SPDX-License-Identifier: GPL-3.0-or-later
# NixOS module for gimbald, Gimbal OS's root service
# (gimbal-manager-prompts/SCOPE-APPS.md, P1). gimbal-nix enables it on
# installed systems. The package brings the D-Bus policy and activation file
# (services.dbus.packages) and the polkit actions (systemPackages).
{ gimbalManager }:
{ config, lib, pkgs, ... }:
let
  cfg = config.services.gimbald;
in
{
  options.services.gimbald = {
    enable = lib.mkEnableOption "gimbald, which installs apps and rebuilds the system for Gimbal Manager";

    package = lib.mkOption {
      type = lib.types.package;
      default = gimbalManager;
      defaultText = "gimbal-manager.packages.x86_64-linux.default";
      description = "The Gimbal Manager package, which contains gimbald.";
    };
  };

  config = lib.mkIf cfg.enable {
    security.polkit.enable = true;
    environment.systemPackages = [ cfg.package ];
    services.dbus.packages = [ cfg.package ];

    systemd.services.gimbald = {
      description = "Gimbal OS system service (installs apps, rebuilds the system)";
      # Started by D-Bus activation on the first call; it stays up after.
      serviceConfig = {
        Type = "dbus";
        BusName = "io.github.kcanady21.Gimbal1";
        ExecStart = "${cfg.package}/bin/gimbald";
        StateDirectory = "gimbal";
        StateDirectoryMode = "0755";
        # A rebuild runs as gimbald's child; let one finish rather than kill
        # it half-way when the service is stopped.
        KillMode = "process";
        TimeoutStopSec = "30min";
        # Not ProtectHome or NoNewPrivileges: `nixos-rebuild switch` runs
        # the activation as plain root and expects the usual access.
        PrivateTmp = true;
      };
      # A switch must not restart gimbald while gimbald is running that
      # switch; a new gimbald starts on the next call after it exits.
      restartIfChanged = false;
      # What the jobs run: the rebuild, Nix, dpkg-deb and unsquashfs to read
      # packages and AppImages, and getent to name the account asking for a
      # recipe.
      path = [
        config.system.build.nixos-rebuild
        config.nix.package
        pkgs.dpkg
        pkgs.squashfsTools
        pkgs.coreutils
        pkgs.git
        pkgs.getent
      ];
      environment.HOME = "/root";
    };
  };
}
