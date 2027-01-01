# Written by `HIBI_WRITE_SCHEMA=1 cargo test`.
{
  programs.hibi = {
    settings = {
      backups.committer = "A \"b\" \${c} $\${d} \\ <a@example.com>";
      colorscheme.dark = "nord";
      editor.spellCheck = false;
      hotkeys = {
        "format.bold" = "super+alt+b";
        save = "";
      };
      tools.typst = "~/bin/typst";
      window.lowercaseUi = true;
    };
    workspaces."~/notes \"q\" \${x}" = {
      backupMinutes = 15;
      backups = true;
      backupsWhenClosed = true;
    };
  };
}
