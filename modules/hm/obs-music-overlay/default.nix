# OBS music overlay: a local page showing the current music volume.
#
# OBS setup (manual, once): add a Browser Source with URL
# http://127.0.0.1:<port>/ at 420x110 to the scene used by the virtual
# camera.
#
# Heart rate card: add a second Browser Source with URL
# http://127.0.0.1:<port>/heart at 200x70.
#
# Brand background: add a Browser Source with URL
# http://127.0.0.1:<port>/brand at 1920x1080 at the bottom of the scene
# (full-frame black background with the Grail and Tiberius marks).
#
# Stock ticker card: add a third Browser Source with URL
# http://127.0.0.1:<port>/stock at 300x100 (about 30px per extra ticker).
#
# Garmin steps card: add a fourth Browser Source with URL
# http://127.0.0.1:<port>/steps at 300x130, enable garminSteps, and run
# `garmin-steps login` once to authenticate.
#
# Limit: the overlay reads PipeWire volume, so it cannot see a hardware
# volume knob that changes the DAC level outside the software mixer.
{
  config,
  lib,
  pkgs,
  inputs,
  ...
}:
let
  inherit (lib)
    mkEnableOption
    mkIf
    mkOption
    types
    ;
  cfg = config.modules.obsMusicOverlay;
  c = config.lib.stylix.colors;

  helper = pkgs.writers.writePython3Bin "garmin-steps" {
    libraries = [ pkgs.python3Packages.garminconnect ];
    flakeIgnore = [ "E501" ];
  } ./helper/garmin_steps.py;

  craneLib = inputs.crane.mkLib pkgs;
  pname = "obs-music-overlay";
  inherit ((lib.importTOML ./Cargo.toml).package) version;

  # Manifest and lockfile only: crane dummifies the sources, so edits to
  # src or the html pages never rebuild the dependency artifacts
  cargoArtifacts = craneLib.buildDepsOnly {
    inherit pname version;
    src = lib.fileset.toSource {
      root = ./.;
      fileset = lib.fileset.unions [
        ./Cargo.toml
        ./Cargo.lock
      ];
    };
  };

  package = craneLib.buildPackage {
    inherit cargoArtifacts pname version;
    src = lib.fileset.toSource {
      root = ./.;
      fileset = lib.fileset.unions [
        ./Cargo.toml
        ./Cargo.lock
        ./src
        ./fixtures
        ./index.html
        ./jam.html
        ./heart.html
        ./brand.html
        ./stock.html
        ./steps.html
        ./helper/garmin_steps.py
      ];
    };
    nativeBuildInputs = [
      pkgs.installShellFiles
      pkgs.makeWrapper
    ];
    doCheck = true;

    postInstall = ''
      share=$out/share/obs-music-overlay
      mkdir -p $share
      install -m644 index.html jam.html heart.html brand.html stock.html steps.html $share/

      wrapProgram $out/bin/obsctl \
        --prefix PATH : ${
          lib.makeBinPath [
            pkgs.pipewire
            pkgs.systemd
          ]
        }

      installShellCompletion --cmd obsctl \
        --bash <($out/bin/obsctl completions bash) \
        --zsh <($out/bin/obsctl completions zsh) \
        --fish <($out/bin/obsctl completions fish)
    '';

    meta.mainProgram = "obsctl";
  };

  # Themed pages live apart from the binary so a colour change never
  # recompiles Rust
  pages = pkgs.runCommand "obs-music-overlay-pages" { } ''
    mkdir -p $out
    cp ${./index.html} $out/index.html
    cp ${./jam.html} $out/jam.html
    cp ${./heart.html} $out/heart.html
    cp ${./brand.html} $out/brand.html
    cp ${./stock.html} $out/stock.html
    cp ${./steps.html} $out/steps.html
    chmod u+w $out/*.html

    substituteInPlace $out/index.html \
      --replace-fail "@ok@" "#${c.base0B}" \
      --replace-fail "@warn@" "#${c.base0A}" \
      --replace-fail "@bad@" "#${c.base08}" \
      --replace-fail "@fg@" "#${c.base05}" \
      --replace-fail "@bg@" "rgba(${c."base00-rgb-r"},${c."base00-rgb-g"},${c."base00-rgb-b"},0.8)"

    substituteInPlace $out/jam.html \
      --replace-fail "@ok@" "#${c.base0B}" \
      --replace-fail "@fg@" "#${c.base05}" \
      --replace-fail "@bg@" "rgba(${c."base00-rgb-r"},${c."base00-rgb-g"},${c."base00-rgb-b"},0.8)"

    substituteInPlace $out/heart.html \
      --replace-fail "@bad@" "#${c.base08}" \
      --replace-fail "@fg@" "#${c.base05}" \
      --replace-fail "@bg@" "rgba(${c."base00-rgb-r"},${c."base00-rgb-g"},${c."base00-rgb-b"},0.8)"

    substituteInPlace $out/stock.html \
      --replace-fail "@ok@" "#${c.base0B}" \
      --replace-fail "@bad@" "#${c.base08}" \
      --replace-fail "@fg@" "#${c.base05}" \
      --replace-fail "@bg@" "rgba(${c."base00-rgb-r"},${c."base00-rgb-g"},${c."base00-rgb-b"},0.8)"

    substituteInPlace $out/steps.html \
      --replace-fail "@ok@" "#${c.base0B}" \
      --replace-fail "@accent@" "#${c.base0D}" \
      --replace-fail "@fg@" "#${c.base05}" \
      --replace-fail "@bg@" "rgba(${c."base00-rgb-r"},${c."base00-rgb-g"},${c."base00-rgb-b"},0.8)"
  '';

in
{
  options.modules.obsMusicOverlay = {
    enable = mkEnableOption "OBS music overlay";
    port = mkOption {
      type = types.port;
      default = 7317;
      description = "Port the overlay server listens on (127.0.0.1 only)";
    };
    heartDevice = mkOption {
      type = types.nullOr types.str;
      default = null;
      description = "Bluetooth MAC of a heart-rate monitor; null disables heart rate";
    };
    stockSymbols = mkOption {
      type = types.nonEmptyListOf types.str;
      default = [ "NVDA" ];
      description = "Ticker symbols shown as rows on the stock card";
    };
    stepGoal = mkOption {
      type = types.nullOr types.ints.positive;
      default = null;
      description = "Daily step goal shown on the steps card; null uses the Garmin goal";
    };
    garminSteps = mkOption {
      type = types.bool;
      default = false;
      description = "Show a Garmin step count card at /steps (run garmin-steps login once)";
    };
  };

  config = mkIf cfg.enable {
    home.packages = [ package ] ++ lib.optional cfg.garminSteps helper;

    systemd.user.services.obs-music-overlay = {
      Unit = {
        Description = "OBS music overlay server";
        After = [ "graphical-session.target" ];
        PartOf = [ "graphical-session.target" ];
      };
      Service = {
        ExecStart = "${lib.getExe package} --port ${toString cfg.port} --html ${pages}/index.html --jam-html ${pages}/jam.html --heart-html ${pages}/heart.html --brand-html ${pages}/brand.html --stock-html ${pages}/stock.html --steps-html ${pages}/steps.html${
          lib.optionalString (cfg.heartDevice != null) " --heart-device ${cfg.heartDevice}"
        }${
          lib.concatMapStrings (s: " --stock-symbol ${lib.escapeShellArg s}") cfg.stockSymbols
        }${lib.optionalString cfg.garminSteps " --garmin-steps ${helper}/bin/garmin-steps"}";
        Environment = lib.optional (cfg.stepGoal != null) "OBSCTL_STEP_GOAL=${toString cfg.stepGoal}";
        Restart = "on-failure";
        RestartSec = 2;
      };
      Install.WantedBy = [ "graphical-session.target" ];
    };
  };
}
