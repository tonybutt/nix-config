{
  config,
  inputs,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.modules.cos;
  inherit (lib) mkEnableOption mkIf;
in
{
  imports = [ inputs.cos.homeManagerModules.default ];

  options.modules.cos.enable = mkEnableOption "cos Chief of Staff daemon and CLI";

  config = mkIf cfg.enable {
    services.cos = {
      enable = true;
      # Secrets stay in the desktop keyring: `cos secret set <name>`.
      settings = {
        vault = "${config.home.homeDirectory}/workspace/work";
        me = "Anthony Butt";
        ui.icons = "nerd";
        claude.backend = "cli";
        poll.every_secs = 5;
        extract.quiet_secs = 30;
        slack = {
          enabled = true;
          allow_channels = [ ];
          api_base = "https://slack-gov.com/api/";
          backfill_days = 7;
        };
        gmail = {
          enabled = true;
          api_base = "https://gmail.googleapis.com/";
          backfill_days = 7;
          poll_minutes = 720;
        };
        meet = {
          enabled = true;
          lookback_days = 7;
          # `cos browser` (or a transcript request) starts this Brave on chrome_url.
          chrome_url = "http://127.0.0.1:9222";
          browser = lib.getExe pkgs.brave;
          profile_dir = "${config.home.homeDirectory}/.config/cos/chrome";
          request_note = "Requesting access to the transcript for my meeting notes.";
        };
        linear = {
          enabled = true;
          teams = [ ];
          people = [ ];
          api_base = "https://api.linear.app/";
          backfill_days = 7;
        };
        people.email_domains = [ "tiberius.com" ];
        # Grant: DM the cos bot in Slack. You always may; `allow` adds others.
        grant = {
          enabled = true;
          allow = [
            "Alec Lucas"
            "Eric Wardner"
          ];
        };
      };
    };

    # The CLI reads ~/.config/cos/config.toml; give it the daemon's settings.
    xdg.configFile."cos/config.toml".source =
      (pkgs.formats.toml { }).generate "cos-config.toml"
        config.services.cos.settings;
  };
}
