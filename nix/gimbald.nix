# SPDX-License-Identifier: GPL-3.0-or-later
# NixOS module for gimbald, Gimbal OS's root service
# (gimbal-manager-prompts/SCOPE-APPS.md, P1). gimbal-nix enables it on
# installed systems. The package brings the D-Bus policy and activation file
# (services.dbus.packages) and the polkit actions (systemPackages).
{ gimbalManager }:
{ config, lib, pkgs, ... }:
let
  cfg = config.services.gimbald;
  busctl = "${config.systemd.package}/bin/busctl";
  retire = "${busctl} --system --auto-start=no call io.github.kcanady21.Gimbal1 /io/github/kcanady21/Gimbal1 io.github.kcanady21.Gimbal1 Retire";
  # A switch that changed gimbald's unit (a newer gimbald is installed)
  # reloads it: gimbald exits once idle, and the next call starts the new
  # one. A gimbald from before P1b has no Retire; it's ended with SIGHUP,
  # once. Never fails: a failed reload would fail the switch.
  reloadScript = pkgs.writeShellScript "gimbald-reload" ''
    out=$(${retire} 2>&1) && exit 0
    case "$out" in
      *"o such method"*|*"no method"*|*UnknownMethod*)
        [ -n "$MAINPID" ] && ${pkgs.coreutils}/bin/kill -HUP "$MAINPID" ;;
    esac
    exit 0
  '';
  # A stop (or shutdown) lets a running job finish, rollback included:
  # gimbald exits once idle, and this waits for it (TimeoutStopSec caps it).
  stopScript = pkgs.writeShellScript "gimbald-stop" ''
    out=$(${retire} 2>&1)
    rc=$?
    case "$out" in
      # From before P1b: systemd's SIGTERM ends it, as it always did.
      *"o such method"*|*"no method"*|*UnknownMethod*) exit 0 ;;
    esac
    waited=0
    while [ -n "$MAINPID" ] && ${pkgs.coreutils}/bin/kill -0 "$MAINPID" 2>/dev/null; do
      # Retired: wait for the job. Not reached (already exiting, or no
      # bus): a few seconds, then systemd's SIGTERM.
      if [ "$rc" -ne 0 ] && [ "$waited" -ge 25 ]; then break; fi
      ${pkgs.coreutils}/bin/sleep 0.2
      waited=$((waited + 1))
    done
    exit 0
  '';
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

    idleExitSeconds = lib.mkOption {
      type = lib.types.ints.unsigned;
      default = 600;
      description = ''
        Seconds gimbald waits with nothing to do before it exits, so the next
        call starts the newest gimbald (D-Bus activation). 0 never exits for
        being idle.
      '';
    };
  };

  config = lib.mkIf cfg.enable (lib.mkMerge [ {
    security.polkit.enable = true;
    # M40 Part C: the weekly run (a user timer, with no one to type a
    # password) hands an admin's app updates to gimbald for the next Gimbal
    # OS update. Nothing installs then: "Update now" still asks, and
    # gimbald takes only newer versions of apps already installed.
    # M45: pinning and unpinning (SetPinned) write apps-pinned.json and mask
    # or unmask system Flatpaks as root: no rebuild, no download, so wheel
    # members need no password (Flatpak's own Configure action would ask).
    # M55: marking a system as known good, or taking the mark off
    # (SetKnownGood), keeps a system that's already here and writes the boot
    # menu again: no rebuild, no download, so the same.
    security.polkit.extraConfig = ''
      polkit.addRule(function (action, subject) {
        if ((action.id == "io.github.kcanady21.gimbal.stage-updates" ||
             action.id == "io.github.kcanady21.gimbal.pin-apps" ||
             action.id == "io.github.kcanady21.gimbal.known-good") &&
            subject.isInGroup("wheel")) {
          return polkit.Result.YES;
        }
      });
    '';
    environment.systemPackages = [ cfg.package ];
    services.dbus.packages = [ cfg.package ];

    # M51: which hidden places an app opens while its room only records.
    # gimbald itself exits when idle, so this is a service of its own. It
    # needs one capability (fanotify), writes nothing and has no network.
    systemd.services.gimbal-watcher = {
      description = "Gimbal: watches what apps in recording rooms open";
      wantedBy = [ "multi-user.target" ];
      serviceConfig = {
        ExecStart = "${cfg.package}/bin/gimbald watch";
        Restart = "on-failure";
        RestartSec = 5;
        RuntimeDirectory = "gimbal-watcher";
        RuntimeDirectoryMode = "0755";
        CapabilityBoundingSet = [ "CAP_SYS_ADMIN" "CAP_DAC_READ_SEARCH" ];
        NoNewPrivileges = true;
        ProtectSystem = "strict";
        PrivateNetwork = true;
        PrivateTmp = true;
        ProtectKernelModules = true;
        ProtectKernelTunables = true;
        ProtectControlGroups = true;
        RestrictAddressFamilies = [ "AF_UNIX" ];
        MemoryMax = "256M";
      };
    };

    systemd.services.gimbald = {
      description = "Gimbal OS system service (installs apps, rebuilds the system)";
      # Started by D-Bus activation on the first call. It exits on its own
      # after idleExitSeconds, or once idle after a switch installed a newer
      # one (reloadIfChanged below), and the next call starts it again
      # (gimbal-manager-prompts/P1b-gimbald-restart-after-update.md).
      serviceConfig = {
        Type = "dbus";
        BusName = "io.github.kcanady21.Gimbal1";
        ExecStart = "${cfg.package}/bin/gimbald";
        StateDirectory = "gimbal";
        StateDirectoryMode = "0755";
        ExecReload = "-${reloadScript}";
        # A stop waits for the running job, rebuild and rollback included,
        # then gimbald exits; KillMode keeps a rebuild child alive should
        # the wait run out.
        ExecStop = "-${stopScript}";
        KillMode = "process";
        TimeoutStopSec = "30min";
        # Not ProtectHome or NoNewPrivileges: `nixos-rebuild switch` runs
        # the activation as plain root and expects the usual access.
        PrivateTmp = true;
      };
      # A switch must not restart gimbald while gimbald is running that
      # switch. It reloads it instead: gimbald exits once its job is done,
      # and the next call starts the new one. (With reloadIfChanged, NixOS
      # writes X-ReloadIfChanged rather than X-RestartIfChanged=false; the
      # line below stays as the reason. When gimbald isn't running, the
      # switch starts it, as the new version; it exits again when idle.)
      reloadIfChanged = true;
      restartIfChanged = false;
      # What the jobs run: the rebuild, Nix, dpkg-deb and unsquashfs to read
      # packages and AppImages, getent to name the account asking for a
      # recipe, git to ask for Gimbal OS's newest commit and for the
      # history (H1), and nice/ionice for the nightly prepare.
      path = [
        config.system.build.nixos-rebuild
        config.nix.package
        pkgs.dpkg
        # tar: a bridged .deb's app name from its desktop file (M30).
        pkgs.gnutar
        pkgs.squashfsTools
        pkgs.coreutils
        pkgs.git
        pkgs.getent
        # ionice, for the nightly prepare (P5e).
        pkgs.util-linux
        # systemd-run, so going back runs switch-to-configuration outside
        # gimbald's unit as nixos-rebuild does (H1); nix-env is in Nix.
        config.systemd.package
        # Drives (M3): cryptsetup unlocks an encrypted drive for its try,
        # ntfs-3g.probe asks whether Windows left an NTFS drive hibernated;
        # mount, findmnt and blkid are in util-linux above.
        pkgs.cryptsetup
        pkgs.ntfs3g
        # Users (M11): chpasswd and chage; loginctl is in systemd above.
        pkgs.shadow
      ]
      # Pinning a system Flatpak (M45): `flatpak mask --system`.
      ++ lib.optional config.services.flatpak.enable config.services.flatpak.package;
      environment.HOME = "/root";
      environment.GIMBALD_IDLE_EXIT = toString cfg.idleExitSeconds;
      # SetKeyboard (M6) checks layouts against xkeyboard-config's list.
      environment.GIMBALD_EVDEV_LST = "${pkgs.xkeyboard_config}/share/X11/xkb/rules/evdev.lst";
      # SetComputer (M12) checks languages and formats against glibc's own
      # locale sources (in glibc itself, already on every system).
      environment.GIMBALD_I18N = "${pkgs.glibc}/share/i18n";
    };
  }
  {
    # Export & restore (gimbal-manager-prompts/M24-export-restore.md, ER9):
    # a restore staged by Gimbal Manager is put in place at the next start,
    # as the person (no root), before Home Manager puts its links back,
    # before logind starts lingering user managers, and before the login
    # screen. Only when one is waiting; gimbal-client also refuses to run
    # while the person's own systemd is up, so a switch never moves files
    # under a running session.
    systemd.services = lib.mapAttrs' (name: u:
      lib.nameValuePair "gimbal-restore-${name}" {
        description = "Put a restored home folder in place for ${name}";
        wantedBy = [ "multi-user.target" ];
        before = [
          "home-manager-${name}.service"
          "systemd-logind.service"
          "systemd-user-sessions.service"
          "display-manager.service"
        ];
        unitConfig = {
          ConditionPathExists = "${u.home}/.local/share/gimbal-restore/pending";
          RequiresMountsFor = u.home;
        };
        restartIfChanged = false;
        serviceConfig = {
          Type = "oneshot";
          User = name;
          ExecStart = "${cfg.package}/bin/gimbal-client finish-restore";
        };
      })
      (lib.filterAttrs (_: u: u.isNormalUser && u.createHome) config.users.users);
  } ]);
}
