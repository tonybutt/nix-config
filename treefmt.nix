{ ... }:
{
  projectRootFile = "flake.nix";
  settings.global.excludes = [
    "CODEOWNERS"
    ".envrc"
    "**/*.encrypted"
    # @token@ templates substituted at build time; prettier splits the tokens.
    "modules/hm/obs-music-overlay/*.html"
    "**/target/**"
  ];
  programs = {
    shellcheck.enable = true;
    shfmt.enable = true;
    # treefmt-nix stopped defaulting this to 2; keep the existing style.
    shfmt.indent_size = 2;
    # Currently, goimports is not working in treefmt, awaiting a fix
    # goimports.enable = true;
    deadnix.enable = true;
    nixfmt.enable = true;
    # Run deadnix first, then run nixfmt by increasing the priority of nixfmt
    nixfmt.priority = 1;
    prettier.enable = true;
    taplo.enable = true;
  };
}
