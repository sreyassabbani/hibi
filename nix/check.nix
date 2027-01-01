# The module, checked without Home Manager and without building the app: what it writes, what
# it declares, and that mistakes are refused. Evaluation does the work.
{ self, pkgs }:

let
  inherit (pkgs) lib;

  # The few Home Manager options the module reads and sets.
  home =
    { lib, ... }:
    let
      any =
        default:
        lib.mkOption {
          type = lib.types.raw;
          inherit default;
        };
    in
    {
      options = {
        assertions = any [ ];
        warnings = any [ ];
        home.homeDirectory = any "/Users/me";
        home.packages = any [ ];
        # Each entry apart, so that one left out by `mkIf` is not there.
        home.file = lib.mkOption {
          type = lib.types.attrsOf lib.types.raw;
          default = { };
        };
        launchd.agents = lib.mkOption {
          type = lib.types.attrsOf lib.types.raw;
          default = { };
        };
        programs.git.enable = any false;
        xdg.enable = any false;
      };
    };

  eval =
    settings:
    (lib.evalModules {
      modules = [
        home
        self.homeModules.default
        {
          _module.args.pkgs = pkgs;
          programs.hibi = {
            enable = true;
            package = null;
          }
          // settings;
        }
      ];
    }).config;

  # What would be written to config.json, and the jobs, as plain data.
  result =
    settings:
    let
      config = eval settings;
      file = config.home.file.".config/hibi/config.json" or null;
    in
    {
      failed = map (a: a.message) (lib.filter (a: !a.assertion) config.assertions);
      file = if file == null then null else file.source;
      jobs = lib.mapAttrs (_: job: job.config) config.launchd.agents;
    };

  example = {
    settings = {
      window.lowercaseUi = true;
      colorscheme.dark = "catppuccin-frappe";
    };
    workspaces."~/notes" = {
      backups = true;
      backupsWhenClosed = true;
    };
  };

  built = result example;
  # What Settings copies, as the app's tests wrote it.
  copied = result (import ./copied.nix).programs.hibi;
  nothing = result { };

  # Whether evaluating it fails, by a thrown message or a failed assertion.
  refused =
    settings:
    let
      tried = builtins.tryEval (
        let
          r = result settings;
        in
        builtins.deepSeq r.failed (builtins.seq (toString r.file) r.failed)
      );
    in
    !tried.success || tried.value != [ ];

  mistakes = {
    "a wrong value" = {
      settings.colorscheme.dark = "frappe";
    };
    "a wrong type" = {
      settings.window.lowercaseUi = "yes";
    };
    "an unknown name" = {
      settings.window.spellCheck = true;
    };
    "an unknown command" = {
      settings.hotkeys."quick-opne" = "super+j";
    };
    "a general setting on a folder" = {
      workspaces."~/notes".lowercaseUi = true;
    };
    "a relative folder" = {
      workspaces."notes".backups = true;
    };
    "backups while closed without backups" = {
      workspaces."~/notes".backupsWhenClosed = true;
    };
    "pulling with nothing to pull" = {
      backup.pullAtLogin = true;
    };
  };
  accepted = lib.filter (name: !refused mistakes.${name}) (lib.attrNames mistakes);

  expected = {
    window.lowercaseUi = true;
    colorscheme.dark = "catppuccin-frappe";
    workspaces."~/notes" = {
      backups = true;
      backupsWhenClosed = true;
    };
  };
in
assert lib.assertMsg (built.failed == [ ]) "the example fails: ${toString built.failed}";
assert lib.assertMsg (nothing.file == null && nothing.jobs == { }) "nothing stated writes nothing";
assert lib.assertMsg (lib.attrNames built.jobs == [ "hibi-backup" ]) "the example has one job";
assert lib.assertMsg (accepted == [ ]) "accepted: ${toString accepted}";
assert lib.assertMsg (copied.failed == [ ]) "what is copied fails: ${toString copied.failed}";
pkgs.runCommand "hibi-module"
  {
    nativeBuildInputs = [
      pkgs.jq
      pkgs.nixfmt
    ];
    expected = builtins.toJSON expected;
    passAsFile = [ "expected" ];
  }
  ''
    diff <(jq -S . "$expectedPath") <(jq -S . ${built.file})
    # Copy as Nix says what Copy as JSON says, and is written as nixfmt writes it.
    diff <(jq -S . ${./copied.json}) <(jq -S . ${copied.file})
    nixfmt --check ${./copied.nix}
    # The Rune that Cargo.toml pins is the one whose hash the flake holds.
    grep -q 'rev = "${(import ./shared.nix { inherit lib; }).runeRev}"' ${../Cargo.toml}
    touch $out
  ''
