# SPDX-License-Identifier: GPL-3.0-or-later
# NixOS module for gimbal-ai, Gimbal's local AI director
# (gimbal-manager-prompts/AI4-the-director.md, docs/director.md): one
# address for every local model, http://127.0.0.1:13300/v1. A user unit,
# never root. It runs only while ~/.config/gimbal-ai/run exists: Gimbal
# Manager creates that marker and starts the unit when AI is on and Local AI
# has a model, and removes it and stops the unit when AI goes off or the last
# model goes. The director also reads ~/.config/gimbal/agents.json itself and
# exits when AI is off. gimbal-nix enables it on installed systems.
{ gimbalManager }:
{ config, lib, pkgs, ... }:
let
  cfg = config.services.gimbal-ai;
  # AI7: Hugging Face's own download program (hf) with the Xet client,
  # from the system's nixpkgs (huggingface-hub 2.4.0, hf-xet 1.8.0 in
  # nixos-26.11, Dec 17, 2026).
  hfEnv = pkgs.python3.withPackages (ps: [ ps.huggingface-hub ps.hf-xet ]);
in
{
  options.services.gimbal-ai = {
    enable = lib.mkEnableOption "gimbal-ai, Gimbal's local AI director (a user service)";

    package = lib.mkOption {
      type = lib.types.package;
      default = gimbalManager;
      defaultText = "gimbal-manager.packages.x86_64-linux.default";
      description = "The Gimbal Manager package, which contains gimbal-ai.";
    };
  };

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [ cfg.package ];
    systemd.user.services.gimbal-ai = {
      description = "Gimbal: local AI director";
      wantedBy = [ "default.target" ];
      unitConfig.ConditionPathExists = "%h/.config/gimbal-ai/run";
      # curl: the adapters' requests to the engines' own addresses. The
      # engines themselves (llama-server, gimbal-maya, ollama, lms, vllm)
      # and systemd-run, systemctl and journalctl are found on the PATH or
      # in /run/current-system/sw/bin, where the system installs them.
      path = [ pkgs.curl config.systemd.package ];
      # Added tools (AI8b): bubblewrap, pasta, iproute2, Node.js LTS, uv and
      # Python 3 come from the store by path, never from what the person
      # installed. Docker comes from the system when its recipe is installed.
      environment = {
        GIMBAL_BWRAP = "${pkgs.bubblewrap}/bin/bwrap";
        GIMBAL_PASTA = "${pkgs.passt}/bin/pasta";
        GIMBAL_IP = "${pkgs.iproute2}/bin/ip";
        GIMBAL_SH = "${pkgs.bash}/bin/bash";
        GIMBAL_NODE = "${pkgs.nodejs}/bin/node";
        GIMBAL_NPM = "${pkgs.nodejs}/bin/npm";
        GIMBAL_UV = "${pkgs.uv}/bin/uv";
        GIMBAL_PYTHON = "${pkgs.python3}/bin/python3";
        UV_PYTHON_DOWNLOADS = "never";
        # Install a model (AI7): hf download, run as the person.
        GIMBAL_HF = "${hfEnv}/bin/hf";
        # Speech (AI9): reading aloud's mp3, opus, aac and flac answers
        # are encoded with ffmpeg from the store; wav and pcm need none.
        GIMBAL_FFMPEG = "${pkgs.ffmpeg-headless}/bin/ffmpeg";
      };
      serviceConfig = {
        ExecStart = "${cfg.package}/bin/gimbal-ai serve";
        Restart = "on-failure";
        RestartSec = 5;
        # A stop waits for the answers in progress (up to 120 s) and stops
        # Project Maya only once it's idle.
        TimeoutStopSec = 150;
        KillMode = "mixed";
      };
    };
  };
}
