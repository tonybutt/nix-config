{ config, lib, ... }:
let
  inherit (lib) mkEnableOption mkIf;
  cfg = config.modules.hyprlock;
  colors = config.lib.stylix.colors;
in
{
  options.modules.hyprlock = {
    enable = mkEnableOption "Enable hyprlock" // {
      default = true;
    };
  };

  config = mkIf cfg.enable {
    programs.hyprlock = {
      enable = true;
      settings = {
        general = {
          hide_cursor = true;
          ignore_empty_input = true;
        };

        background = [
          {
            monitor = "";
            path = config.modules.hyprpaper.wallpaper;
            blur_passes = 3;
            blur_size = 8;
          }
        ];

        input-field = [
          {
            monitor = "";
            size = "650, 100";
            position = "0, 0";
            halign = "center";
            valign = "center";

            outline_thickness = 4;
            rounding = 0;

            outer_color = "rgb(${colors.base0D})";
            inner_color = "rgb(${colors.base00})";
            font_color = "rgb(${colors.base05})";
            check_color = "rgb(${colors.base0B})";
            fail_color = "rgb(${colors.base08})";

            font_family = "JetBrainsMono Nerd Font";
            # Empty placeholder: the PAM prompt is shown by the label above the
            # field instead. fade_on_empty with fade_timeout = 0 keeps the field
            # hidden until the user types.
            placeholder_text = "";
            fail_text = "<i>$FAIL ($ATTEMPTS)</i>";

            fade_on_empty = true;
            fade_timeout = 0;
            shadow_passes = 0;
          }
        ];

        label = [
          # Time
          {
            monitor = "";
            text = ''cmd[update:1000] echo "$(date +"%H:%M")"'';
            color = "rgb(${colors.base05})";
            font_size = 120;
            font_family = "JetBrainsMono Nerd Font";
            position = "0, 200";
            halign = "center";
            valign = "center";
          }
          # Date
          {
            monitor = "";
            text = ''cmd[update:1000] echo "$(date +"%A, %d %B")"'';
            color = "rgb(${colors.base04})";
            font_size = 24;
            font_family = "JetBrainsMono Nerd Font";
            position = "0, 100";
            halign = "center";
            valign = "center";
          }
          # PAM prompt, placed below the input field. Maps the PAM
          # conversation step to a message:
          # pam_u2f's cue ("Place your finger on the YubiKey") shows the
          # touch message, and the "Password:" prompt shows the password
          # message. hyprlock substitutes $PAMPROMPT before the shell runs.
          # The 250 ms update is needed because hyprlock does not force a
          # redraw when pam_u2f's info message sets the prompt.
          {
            monitor = "";
            text = ''cmd[update:250] case '$PAMPROMPT' in *YubiKey*) echo "Touch your YubiKey" ;; Password*) echo "Enter your password" ;; esac'';
            color = "rgb(${colors.base0D})";
            font_size = 24;
            font_family = "JetBrainsMono Nerd Font";
            position = "0, -90";
            halign = "center";
            valign = "center";
          }
        ];
      };
    };
  };
}
