# SPDX-License-Identifier: GPL-3.0-or-later
{
  description = "Gimbal Manager, the settings and app manager for Gimbal OS";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs = { self, nixpkgs, ... }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      inherit (pkgs) lib;

      # The rooms' filter for the session bus (M51 C): xdg-dbus-proxy with an
      # `--open` mode, which allows everything but the names it's given.
      # Upstream's own modes are unchanged.
      dbus-proxy = pkgs.xdg-dbus-proxy.overrideAttrs (old: {
        patches = (old.patches or [ ]) ++ [ ./nix/xdg-dbus-proxy-open.patch ];
      });

      gimbal-manager = pkgs.rustPlatform.buildRustPackage {
        pname = "gimbal-manager";
        version = (lib.importTOML ./Cargo.toml).workspace.package.version;
        src = lib.fileset.toSource {
          root = ./.;
          fileset = lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./crates ./packaging ];
        };
        cargoLock.lockFile = ./Cargo.lock;
        # gimbal-client (gm-system) is what `gimbal update` and the nightly
        # prepare use to ask gimbald (P5e).
        # gimbal-accents: hold a key for accents (M7), a user service.
        # gimbal-portal: the Background portal's backend (M23), started by
        # D-Bus.
        # gimbal-ai: the local AI director (AI4), a user service
        # (nix/gimbal-ai.nix).
        cargoBuildFlags = [ "-p" "gm-ui" "-p" "gimbald" "-p" "gm-system" "-p" "gimbal-accents" "-p" "gimbal-portal" "-p" "gimbal-ai" ];
        nativeBuildInputs = [ pkgs.pkg-config pkgs.wrapGAppsHook4 ];
        # libpulseaudio: Settings → Sound talks to PipeWire's PulseAudio
        # server through libpulse (M4).
        # libxkbcommon: gimbal-accents reads keys with xkbcommon (M7).
        buildInputs = [ pkgs.glib pkgs.gtk4 pkgs.libadwaita pkgs.libpulseaudio pkgs.libxkbcommon ];
        # The UI tests need a display; scripts/check.sh runs them.
        doCheck = false;
        # The Apps tab's preview reads .deb files with dpkg-deb, unprivileged.
        # M50: pasta records the sandbox's connections, strace which
        # program made each, grim takes the trial's picture, git reads a
        # project folder.
        # Install commands run in a bubblewrap sandbox, with curl and wget
        # for the scripts (they're on the sandbox's PATH too). The assistant
        # (P6c3) sends requests with curl and keeps its key with secret-tool.
        # An AppImage's preview is read with unsquashfs (P5a); "Run once"
        # uses the system's appimage-run (programs.appimage), from the PATH.
        preFixup = ''
          gappsWrapperArgs+=(--prefix PATH : "${lib.makeBinPath [ pkgs.dpkg pkgs.squashfsTools pkgs.bubblewrap pkgs.curl pkgs.wget pkgs.bashInteractive pkgs.libsecret pkgs.passt pkgs.strace pkgs.grim pkgs.gitMinimal ]}")
          # Settings → Keyboard's layout list (M6): xkeyboard-config's own,
          # since an installed system has none on its path.
          gappsWrapperArgs+=(--set-default GIMBAL_EVDEV_LST "${pkgs.xkeyboard_config}/share/X11/xkb/rules/evdev.lst")
          # Settings → Time & language (M12): glibc's locale sources for the
          # languages, formats and their preview, and tzdata's zone tables.
          gappsWrapperArgs+=(--set-default GIMBAL_I18N "${pkgs.glibc}/share/i18n")
          gappsWrapperArgs+=(--set-default GIMBAL_ZONEINFO "${pkgs.tzdata}/share/zoneinfo")
          # Settings → Printers (M13): CUPS's own tools (ipptool, lpoptions,
          # lp, cancel, ippfind) and its test page.
          gappsWrapperArgs+=(--suffix PATH : "${lib.makeBinPath [ pkgs.cups ]}")
          gappsWrapperArgs+=(--set-default GIMBAL_CUPS_TESTPRINT "${pkgs.libcupsfilters}/share/cups/data/testprint")
        '';
        # Built-in paths read with option_env! by the apt bridge (M30) and
        # gimbal-ai's sandbox (AI8b r1): a runtime GIMBAL_* variable wins,
        # then these, then PATH, so a director started outside its unit
        # still finds them.
        GIMBAL_BWRAP = "${pkgs.bubblewrap}/bin/bwrap";
        GIMBAL_DBUS_PROXY = "${dbus-proxy}/bin/xdg-dbus-proxy";
        GIMBAL_PASTA = "${pkgs.passt}/bin/pasta";
        GIMBAL_DPKG_DEB = "${pkgs.dpkg}/bin/dpkg-deb";
        GIMBAL_IP = "${pkgs.iproute2}/bin/ip";
        GIMBAL_SH = "${pkgs.bash}/bin/bash";
        GIMBAL_NODE = "${pkgs.nodejs}/bin/node";
        GIMBAL_NPM = "${pkgs.nodejs}/bin/npm";
        GIMBAL_UV = "${pkgs.uv}/bin/uv";
        GIMBAL_PYTHON = "${pkgs.python3}/bin/python3";
        UV_PYTHON_DOWNLOADS = "never";
        postFixup = ''
          mv -f "$out/bin/.gimbal-apt-bridge-wrapped" "$out/bin/gimbal-apt-bridge"
          # The same for what starts apps in their rooms (M51): the wrapper's
          # settings would reach every one of them.
          mv -f "$out/bin/.gimbal-room-wrapped" "$out/bin/gimbal-room"
          # What an app's own Update button calls (M54): gimbal-room by other
          # names, first on the PATH of the apps that need them only.
          mkdir -p "$out/libexec/gimbal-room/stand-ins"
          ln -s "$out/bin/gimbal-room" "$out/libexec/gimbal-room/stand-ins/dpkg"
          ln -s "$out/bin/gimbal-room" "$out/libexec/gimbal-room/stand-ins/pkexec"
        '';
        postInstall = ''
          install -Dm644 packaging/io.github.kcanady21.GimbalManager.desktop \
            "$out/share/applications/io.github.kcanady21.GimbalManager.desktop"
          # Settings → Displays in the app menu (M2, DS1).
          install -Dm644 packaging/io.github.kcanady21.GimbalManager.Displays.desktop \
            "$out/share/applications/io.github.kcanady21.GimbalManager.Displays.desktop"
          install -Dm644 packaging/gimbald/io.github.kcanady21.Gimbal1.conf \
            "$out/share/dbus-1/system.d/io.github.kcanady21.Gimbal1.conf"
          install -Dm644 packaging/gimbald/io.github.kcanady21.gimbal.policy \
            "$out/share/polkit-1/actions/io.github.kcanady21.gimbal.policy"
          mkdir -p "$out/share/dbus-1/system-services"
          substitute packaging/gimbald/io.github.kcanady21.Gimbal1.service.in \
            "$out/share/dbus-1/system-services/io.github.kcanady21.Gimbal1.service" \
            --replace-fail @gimbald@ "$out/bin/gimbald"
          # The Background portal's backend (M23): its portal file, and the
          # session-bus service that starts it.
          install -Dm644 packaging/portal/gimbal-manager.portal \
            "$out/share/xdg-desktop-portal/portals/gimbal-manager.portal"
          mkdir -p "$out/share/dbus-1/services"
          substitute packaging/portal/org.freedesktop.impl.portal.desktop.gimbal-manager.service.in \
            "$out/share/dbus-1/services/org.freedesktop.impl.portal.desktop.gimbal-manager.service" \
            --replace-fail @gimbal-portal@ "$out/bin/gimbal-portal"
        '';
        meta = {
          description = "Settings and app manager for Gimbal OS";
          homepage = "https://github.com/Kcanady21/gimbal-manager";
          license = lib.licenses.gpl3Plus;
          mainProgram = "gimbal-manager";
          platforms = [ system ];
        };
      };
      # The gm-apps terminal driver (crates/gm-system/examples), for the VM
      # test below. Not installed anywhere.
      gm-apps = gimbal-manager.overrideAttrs (old: {
        pname = "gm-apps";
        cargoBuildFlags = [ "-p" "gm-system" "--example" "gm-apps" ];
        postInstall = "";
        postFixup = "";
        installPhase = ''
          runHook preInstall
          install -Dm755 "$(find target -path '*/release/examples/gm-apps' -type f | head -1)" "$out/bin/gm-apps"
          runHook postInstall
        '';
      });
      # The same for the sandbox (crates/gm-system/examples/gm-sandbox.rs);
      # it gets the app's PATH (bubblewrap, curl, wget, bash).
      # And for the assistant's lookup and request (gm-assistant).
      gm-assistant = gimbal-manager.overrideAttrs (old: {
        pname = "gm-assistant";
        cargoBuildFlags = [ "-p" "gm-system" "--example" "gm-assistant" ];
        postInstall = "";
        postFixup = "";
        installPhase = ''
          runHook preInstall
          install -Dm755 "$(find target -path '*/release/examples/gm-assistant' -type f | head -1)" "$out/bin/gm-assistant"
          runHook postInstall
        '';
      });
      # Settings → Sound's driver (crates/gm-system/examples/gm-sound.rs,
      # M4) for the build VM.
      gm-sound = gimbal-manager.overrideAttrs (old: {
        pname = "gm-sound";
        cargoBuildFlags = [ "-p" "gm-system" "--example" "gm-sound" ];
        postInstall = "";
        postFixup = "";
        installPhase = ''
          runHook preInstall
          install -Dm755 "$(find target -path '*/release/examples/gm-sound' -type f | head -1)" "$out/bin/gm-sound"
          runHook postInstall
        '';
      });
      # Settings → Bluetooth's driver (crates/gm-system/examples/
      # gm-bluetooth.rs, M5) for the build VM.
      gm-bluetooth = gimbal-manager.overrideAttrs (old: {
        pname = "gm-bluetooth";
        cargoBuildFlags = [ "-p" "gm-system" "--example" "gm-bluetooth" ];
        postInstall = "";
        postFixup = "";
        installPhase = ''
          runHook preInstall
          install -Dm755 "$(find target -path '*/release/examples/gm-bluetooth' -type f | head -1)" "$out/bin/gm-bluetooth"
          runHook postInstall
        '';
      });
      # Settings → Network's driver (crates/gm-network/examples/gm-net.rs,
      # M10) for the build VM.
      gm-net = gimbal-manager.overrideAttrs (old: {
        pname = "gm-net";
        cargoBuildFlags = [ "-p" "gm-network" "--example" "gm-net" ];
        postInstall = "";
        postFixup = "";
        installPhase = ''
          runHook preInstall
          install -Dm755 "$(find target -path '*/release/examples/gm-net' -type f | head -1)" "$out/bin/gm-net"
          runHook postInstall
        '';
      });
      gm-sandbox = gimbal-manager.overrideAttrs (old: {
        pname = "gm-sandbox";
        cargoBuildFlags = [ "-p" "gm-system" "--example" "gm-sandbox" ];
        postInstall = "";
        postFixup = "";
        installPhase = ''
          runHook preInstall
          install -Dm755 "$(find target -path '*/release/examples/gm-sandbox' -type f | head -1)" "$out/bin/gm-sandbox"
          runHook postInstall
        '';
      });
    in
    {
      packages.${system} = {
        inherit gimbal-manager;
        # Test drivers for the build VM; not installed anywhere.
        inherit gm-apps gm-sandbox gm-assistant gm-sound gm-bluetooth gm-net;
        default = gimbal-manager;
      };
      # gimbald (root) and gimbal-ai's user unit (AI4); gimbal-nix imports
      # this one module and enables both.
      nixosModules.default = {
        imports = [
          (import ./nix/gimbald.nix { gimbalManager = gimbal-manager; })
          (import ./nix/gimbal-ai.nix { gimbalManager = gimbal-manager; })
        ];
      };
      nixosModules.gimbald = import ./nix/gimbald.nix { gimbalManager = gimbal-manager; };
      nixosModules.gimbal-ai = import ./nix/gimbal-ai.nix { gimbalManager = gimbal-manager; };
      checks.${system} = {
        gimbald = import ./nix/gimbald-test.nix {
          inherit pkgs;
          gimbaldModule = self.nixosModules.default;
          inherit gm-apps;
        };
        # Systems marked as known good (M55), with the real boot loader.
        known-good = import ./nix/known-good-test.nix {
          inherit pkgs;
          gimbaldModule = self.nixosModules.default;
        };
        # Rooms (M51), with the watcher as root.
        rooms = import ./nix/rooms-test.nix {
          inherit pkgs;
          gimbaldModule = self.nixosModules.default;
        };
      };
    };
}
