{
  inputs,
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.modules.ai.rtk;
  inherit (lib)
    mkIf
    mkEnableOption
    mkOption
    types
    ;
  rtk = lib.getExe cfg.package;
  instructions = pkgs.runCommand "rtk-instructions" { } ''
    export HOME="$TMPDIR"
    export XDG_CONFIG_HOME="$TMPDIR/.config"
    export XDG_DATA_HOME="$TMPDIR/.local/share"
    ${rtk} init --global --auto-patch --no-trust-filters < /dev/null
    install -Dm644 "$HOME/.claude/RTK.md" "$out"
  '';
in
{
  options.modules.ai.rtk = {
    enable = mkEnableOption "Enable rtk - CLI proxy that condenses command output for Claude Code";

    package = mkOption {
      type = types.package;
      default = inputs.llm-agents.packages.${pkgs.stdenv.hostPlatform.system}.rtk;
      description = "The rtk package to install";
    };
  };

  config = mkIf cfg.enable {
    home = {
      packages = [ cfg.package ];
      file.".claude/RTK.md".source = instructions;
      file.".claude/CLAUDE.md".text = "@RTK.md";
    };

    # claude-settings unions arrays, so hooks pinned to old rtk store paths
    # would linger forever; drop them before the merge
    home.activation.rtk-prune-hooks =
      lib.hm.dag.entryBetween [ "claude-settings" ] [ "writeBoundary" ]
        ''
          SETTINGS="$HOME/.claude/settings.json"
          if [ -f "$SETTINGS" ]; then
            ${lib.getExe pkgs.jq} '
              if (.hooks.PreToolUse | type) == "array" then
                .hooks.PreToolUse |= (
                  map(.hooks |= map(select((.command // "")
                    | test("^/nix/store/[^/]+-rtk-[^/]+/bin/rtk hook claude$") | not)))
                  | map(select(.hooks | length > 0))
                )
              else . end
            ' "$SETTINGS" > "$SETTINGS.tmp"
            mv "$SETTINGS.tmp" "$SETTINGS"
          fi
        '';

    modules.ai.claude-settings.hooks.PreToolUse = [
      {
        matcher = "Bash";
        hooks = [
          {
            type = "command";
            # Stable profile path: a store path breaks running sessions once
            # an rtk update gets garbage-collected
            command = "${config.home.profileDirectory}/bin/rtk hook claude";
          }
        ];
      }
    ];
  };
}
