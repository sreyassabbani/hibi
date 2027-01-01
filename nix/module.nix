# `programs.hibi`: Hibi's config file and backups, for Home Manager.
#
# The settings are generated from ./options.json, which Hibi's own table of settings writes, so
# a setting added to the app is an option here.
self:
{
  config,
  lib,
  pkgs,
  ...
}:

let
  inherit (lib)
    concatMap
    concatStringsSep
    filter
    filterAttrs
    hasPrefix
    isString
    literalExpression
    mapAttrs
    mapAttrsToList
    mkOption
    mkIf
    optional
    optionalAttrs
    types
    ;

  cfg = config.programs.hibi;
  home = config.home.homeDirectory;
  packages = self.packages.${pkgs.stdenv.hostPlatform.system} or { };

  schema = (lib.importJSON ./options.json).options;
  ofScope = scope: filter (o: o.scope == scope) schema;
  isHotkeys = o: o.type == "attrsOfStr";

  show = value: builtins.toJSON value;

  # The names a wrong one may have meant: the same but for case, or a letter or two off.
  near =
    name: names:
    let
      low = lib.toLower;
      distance = other: lib.strings.levenshtein (low name) (low other);
    in
    filter (other: distance other <= 2) (lib.sort (a: b: distance a < distance b) names);

  # ---- Values -------------------------------------------------------------------------------

  # What a setting accepts, and the words for it.
  plain =
    o:
    if o.type == "bool" then
      types.bool
    else if o.type == "enum" then
      types.enum o.values
    else if o.type == "int" then
      types.ints.between (builtins.elemAt o.range 0) (builtins.elemAt o.range 1)
    else if o.type == "path" then
      types.addCheck types.str (s: hasPrefix "/" s || hasPrefix "~/" s)
      // {
        description = "path of a program, absolute or starting with ~/";
      }
    else if o.format or null == "Name <email>" then
      types.strMatching "[[:space:]]*[^<>\n]*[^<>[:space:]][^<>\n]*<[^<>\n]*[^<>[:space:]][^<>\n]*>[[:space:]]*"
      // {
        description = ''string written "Name <email>"'';
      }
    else
      types.addCheck types.str (s: s != "") // { description = "non-empty string"; };

  # As `plain`, but a value it refuses is reported with what the setting is for.
  described =
    o: type:
    lib.mkOptionType {
      name = "hibiSetting";
      inherit (type) description;
      descriptionClass = type.descriptionClass or "composite";
      # Refused in `merge`, which can say more than a failed check.
      check = _: true;
      merge =
        loc: defs:
        let
          bad = filter (d: !type.check d.value) defs;
          wrong = (builtins.head bad).value;
          shown =
            if lib.strings.isConvertibleWithToString wrong || builtins.isAttrs wrong then
              lib.generators.toPretty { multiline = false; } wrong
            else
              show wrong;
          close =
            if o.type != "enum" || !isString wrong || wrong == "" then
              [ ]
            else
              lib.unique (
                filter (v: lib.hasInfix (lib.toLower wrong) (lib.toLower v)) o.values ++ near wrong o.values
              );
        in
        if bad == [ ] then
          type.merge loc defs
        else
          throw (
            concatStringsSep "\n" (
              [
                "${lib.showOption loc} can’t be ${shown}."
                ""
                "  ${o.description}"
                (
                  if o.type == "enum" then
                    "  Accepted: ${concatStringsSep ", " (map show o.values)}"
                  else
                    "  Accepted: ${type.description}"
                )
              ]
              ++ optional (close != [ ]) "  Did you mean ${show (builtins.head close)}?"
              ++ [ "  Set in ${(builtins.head bad).file}." ]
            )
          );
    };

  defaultWords =
    o:
    if o.default == null then
      ""
    else if o.default == "\t" then
      " Hibi's default is a tab."
    else
      " Hibi's default is `${show o.default}`.";

  exampleOf =
    o:
    let
      byName = {
        "colorscheme.mode" = "dark";
        "colorscheme.dark" = "catppuccin-frappe";
        "colorscheme.light" = "catppuccin-latte";
        "editor.keybindings" = "vim";
        "backups.committer" = "Notes backup <notes@example.com>";
        "backups" = true;
        "backupsWhenClosed" = true;
        "backupMinutes" = 15;
        "dailyNotes" = true;
        "displayMath" = "typst";
        "buildRecipe" = "build";
        "exportRecipe" = "export";
        "cleanRecipe" = "clean";
        "typst" = literalExpression ''"''${pkgs.typst}/bin/typst"'';
        "tectonic" = literalExpression ''"''${pkgs.tectonic}/bin/tectonic"'';
        "tools.typst" = literalExpression ''"''${pkgs.typst}/bin/typst"'';
        "tools.tectonic" = literalExpression ''"''${pkgs.tectonic}/bin/tectonic"'';
        "tools.pandoc" = literalExpression ''"''${pkgs.pandoc}/bin/pandoc"'';
      };
      name = concatStringsSep "." o.path;
    in
    byName.${name} or (if o.type == "bool" then !(o.default == true) else null);

  settingOption =
    o:
    let
      example = exampleOf o;
    in
    mkOption (
      {
        type = types.nullOr (described o (plain o));
        default = null;
        description = o.description + defaultWords o + " Unset, it is left to Hibi.";
      }
      // optionalAttrs (example != null) { inherit example; }
    );

  # ---- Names --------------------------------------------------------------------------------

  generalNames = map (o: concatStringsSep "." o.path) (filter (o: !isHotkeys o) (ofScope "general"));
  workspaceNames = map (o: builtins.head o.path) (ofScope "workspace");

  # A name that isn't a setting, with where it may have been meant to go. `prefix` is where
  # the settings of this kind live, and `here` the names that belong at this place.
  unknown =
    { here, inWorkspace }:
    lib.mkOptionType {
      name = "unknownHibiSetting";
      description = "not a setting";
      check = _: true;
      merge =
        loc: defs:
        let
          name = lib.last loc;
          parent = lib.init loc;
          under = names: map (n: lib.showOption (parent ++ [ n ])) names;
          # The same name in another group, or at the other level.
          elsewhere =
            if inWorkspace then
              map (full: "programs.hibi.settings.${full}") (
                filter (full: lib.toLower (lib.last (lib.splitString "." full)) == lib.toLower name) generalNames
              )
            else
              map (full: "programs.hibi.settings.${full}") (
                filter (full: lib.toLower (lib.last (lib.splitString "." full)) == lib.toLower name) generalNames
              )
              ++ map (n: "programs.hibi.workspaces.<folder>.${n}") (
                filter (n: lib.toLower n == lib.toLower name) workspaceNames
              );
          suggestions = if elsewhere != [ ] then elsewhere else under (near name here);
        in
        throw (
          concatStringsSep "\n" (
            [ "${lib.showOption loc} isn’t a setting of Hibi." ]
            ++ optional (suggestions != [ ]) (
              "\n  Did you mean ${concatStringsSep " or " (lib.take 3 suggestions)}?"
            )
            ++ [
              ""
              "  The settings are listed in docs/nix.md."
              "  Set in ${(builtins.head defs).file}."
            ]
          )
        );
    };

  # ---- Modules ------------------------------------------------------------------------------

  hotkeys =
    o:
    mkOption {
      default = { };
      description = o.description + " Shortcuts are written as `super+shift+p`.";
      example = {
        "quick-open" = "super+j";
        "format.highlight" = "";
      };
      type = types.submodule {
        options = lib.genAttrs o.keys (
          id:
          mkOption {
            type = types.nullOr (
              described {
                type = "str";
                description = "The shortcut of the command ${id}. Empty leaves it without one.";
              } types.str
            );
            default = null;
            description = "The shortcut of the command `${id}`. Empty leaves it without one.";
          }
        );
        freeformType = types.attrsOf (unknown {
          here = o.keys;
          inWorkspace = false;
        });
      };
    };

  # The groups of `settings`: `window`, `editor` and so on.
  groups =
    let
      general = filter (o: !isHotkeys o) (ofScope "general");
    in
    mapAttrs (
      group: options:
      mkOption {
        default = { };
        description = "Hibi's `${group}` settings.";
        type = types.submodule {
          options = lib.listToAttrs (
            map (o: lib.nameValuePair (builtins.elemAt o.path 1) (settingOption o)) options
          );
          freeformType = types.attrsOf (unknown {
            here = map (o: builtins.elemAt o.path 1) options;
            inWorkspace = false;
          });
        };
      }
    ) (lib.groupBy (o: builtins.head o.path) general);

  settingsModule = {
    options =
      groups
      // lib.listToAttrs (
        map (o: lib.nameValuePair (builtins.head o.path) (hotkeys o)) (filter isHotkeys (ofScope "general"))
      );
    freeformType = types.attrsOf (unknown {
      here = builtins.attrNames groups ++ [ "hotkeys" ];
      inWorkspace = false;
    });
  };

  workspaceModule = {
    options = lib.listToAttrs (
      map (o: lib.nameValuePair (builtins.head o.path) (settingOption o)) (ofScope "workspace")
    );
    freeformType = types.attrsOf (unknown {
      here = workspaceNames;
      inWorkspace = true;
    });
  };

  # ---- What is written ----------------------------------------------------------------------

  paths = scope: map (o: o.path) (filter (o: o.type == "path") (ofScope scope));
  expand = path: if hasPrefix "~/" path then home + lib.removePrefix "~" path else path;
  # Only what was stated: no nulls, and no groups left empty. Reading each value is also what
  # reports a wrong name.
  stated = filterAttrs (_: v: v != null && v != { });

  generalJson =
    let
      group =
        name: values:
        stated (
          mapAttrs (
            key: value:
            if value != null && builtins.elem [ name key ] (paths "general") then expand value else value
          ) values
        );
    in
    stated (mapAttrs group cfg.settings);

  workspacesJson = stated (
    mapAttrs (
      _: values:
      stated (
        mapAttrs (
          key: value:
          if value != null && builtins.elem [ key ] (paths "workspace") then expand value else value
        ) values
      )
    ) cfg.workspaces
  );

  json = generalJson // optionalAttrs (workspacesJson != { }) { workspaces = workspacesJson; };

  # ---- Backups ------------------------------------------------------------------------------

  # The folder a key names, however it is spelled.
  folderOf = key: lib.removeSuffix "/" (expand key);

  closed = filter (key: cfg.workspaces.${key}.backupsWhenClosed == true) (
    builtins.attrNames cfg.workspaces
  );

  log = "${home}/Library/Logs/Hibi/backup.log";
  gpgHome = config.programs.gpg.homedir or "${home}/.gnupg";

  job = arguments: extra: {
    enable = true;
    config = {
      ProgramArguments = [
        (lib.getExe cfg.backupPackage)
        "--closed"
        "--notify"
        "--log"
        log
      ]
      ++ arguments;
      # Git comes from Nix. SSH is left to /usr/bin, whose Keychain support unlocks keys
      # from launchd, and notifications to its osascript.
      EnvironmentVariables = {
        PATH = "${lib.makeBinPath cfg.backup.path}:/usr/bin:/bin:/usr/sbin:/sbin";
      }
      // optionalAttrs (config.programs.gpg.enable or false && gpgHome != "${home}/.gnupg") {
        GNUPGHOME = gpgHome;
      }
      // optionalAttrs (config.xdg.enable && config.xdg.configHome != "${home}/.config") {
        XDG_CONFIG_HOME = config.xdg.configHome;
      };
      StandardOutPath = log;
      StandardErrorPath = log;
      ProcessType = "Background";
      # Login Items then names the job after the app.
      AssociatedBundleIdentifiers = [ "is.sreyas.hibi-native" ];
    }
    // extra;
  };

  gitDefault = [
    (if config.programs.git.enable then config.programs.git.package else pkgs.git)
  ]
  ++ optional (config.programs.git.enable && config.programs.git.lfs.enable) pkgs.git-lfs;
in
{
  options.programs.hibi = {
    enable = lib.mkEnableOption "Hibi, a Markdown notes app for macOS";

    package = mkOption {
      type = types.nullOr types.package;
      default = packages.hibi or null;
      defaultText = literalExpression "inputs.hibi.packages.\${system}.hibi";
      description = ''
        The app, installed into Home Manager's applications folder. Building it takes several
        minutes the first time. `null` installs no app, for one installed with
        `tools/install-native`.
      '';
    };

    backupPackage = mkOption {
      type = types.package;
      default = packages.hibi-backup;
      defaultText = literalExpression "inputs.hibi.packages.\${system}.hibi-backup";
      description = "The `hibi-backup` put on PATH and run by the backup jobs.";
    };

    settings = mkOption {
      type = types.submodule settingsModule;
      default = { };
      example = literalExpression ''
        {
          window.lowercaseUi = true;
          colorscheme.dark = "catppuccin-frappe";
          hotkeys."quick-open" = "super+j";
        }
      '';
      description = ''
        General settings, named as in `~/.config/hibi/config.json`. Only what is set here is
        written there; everything else is chosen in Hibi's Settings, which can also change
        these until their value here changes.
      '';
    };

    workspaces = mkOption {
      type = types.attrsOf (types.submodule workspaceModule);
      default = { };
      example = literalExpression ''
        {
          "~/notes" = {
            backups = true;
            backupsWhenClosed = true;
          };
        }
      '';
      description = "Settings of one folder each, by its absolute path or one starting with `~/`.";
    };

    backup = {
      pullAtLogin = mkOption {
        type = types.bool;
        default = false;
        description = ''
          Bring in the remote's commits at login, for the folders that are backed up while
          Hibi is closed.
        '';
      };

      path = mkOption {
        type = types.listOf types.package;
        default = gitDefault;
        defaultText = literalExpression "[ config.programs.git.package or pkgs.git ] # and git-lfs if enabled";
        description = ''
          What the backup jobs find on PATH, before `/usr/bin` and `/bin`: Git, and whatever
          its hooks and signing need.
        '';
      };
    };
  };

  config = mkIf cfg.enable {
    assertions = [
      {
        assertion = pkgs.stdenv.hostPlatform.isDarwin;
        message = "programs.hibi: Hibi runs on macOS only.";
      }
      {
        assertion = !cfg.backup.pullAtLogin || closed != [ ];
        message = ''
          programs.hibi.backup.pullAtLogin pulls the folders backed up while Hibi is closed, and
          there are none. Set backups and backupsWhenClosed for one under
          programs.hibi.workspaces, or remove pullAtLogin.
        '';
      }
    ]
    ++ concatMap (
      key:
      let
        values = cfg.workspaces.${key};
        at = "programs.hibi.workspaces.${show key}";
        same = filter (other: folderOf other == folderOf key) (builtins.attrNames cfg.workspaces);
      in
      [
        {
          assertion = hasPrefix "/" key || hasPrefix "~/" key;
          message = "${at}: write the folder as an absolute path or one starting with ~/.";
        }
        {
          assertion = builtins.length same < 2 || key != builtins.head same;
          message = "${at}: ${concatStringsSep " and " (map show same)} are the same folder. Keep one.";
        }
        {
          assertion = values.backupsWhenClosed != true || values.backups == true;
          message = "${at}.backupsWhenClosed does nothing without backups. Add `backups = true;` beside it, or remove backupsWhenClosed.";
        }
        {
          assertion = values.dailyLog != true || values.dailyNotes != false;
          message = "${at}.dailyLog is part of daily notes. Remove `dailyNotes = false;`, or dailyLog.";
        }
      ]
    ) (builtins.attrNames cfg.workspaces);

    warnings = optional (cfg.package != null && (config.targets.darwin.linkApps.enable or false)) ''
      programs.hibi: Home Manager only links apps for your home.stateVersion, and Spotlight
      doesn't index links. To find Hibi with Spotlight, set
        targets.darwin.copyApps.enable = true;
        targets.darwin.linkApps.enable = false;
    '';

    home.packages = [ cfg.backupPackage ] ++ optional (cfg.package != null) cfg.package;

    # Nothing stated, no file: one written by hand stays.
    home.file.".config/hibi/config.json" = mkIf (json != { }) {
      source = (pkgs.formats.json { }).generate "hibi-config.json" json;
    };

    launchd.agents = mkIf (closed != [ ]) (
      {
        # Woken every minute; leaves at once unless a backup is due. Which folders, how often
        # and whether at all it reads from the settings, so Settings in the app still counts.
        hibi-backup = job [ ] { StartInterval = 60; };
      }
      // optionalAttrs cfg.backup.pullAtLogin {
        hibi-backup-login = job [ "--pull" ] { RunAtLoad = true; };
      }
    );
  };
}
