//! Shell glue. Each script calls back into `--line`, so candidates never go
//! stale and there is no second implementation to keep in sync.

pub(super) fn script(shell: &str) -> Result<&'static str, String> {
    match shell {
        "bash" => Ok(BASH),
        "zsh" => Ok(ZSH),
        "fish" => Ok(FISH),
        other => Err(format!("unknown shell `{other}`; use bash, zsh or fish")),
    }
}

const BASH: &str = "\
_jsrex() {
  mapfile -t COMPREPLY < <(jsrex complete --line \"$COMP_LINE\" --point \"$COMP_POINT\" --shell bash)
}
complete -F _jsrex jsrex
";

const ZSH: &str = "\
#compdef jsrex
_jsrex() {
  local -a items
  items=(\"${(@f)$(jsrex complete --line \"$BUFFER\" --point \"$((CURSOR - 1))\" --shell zsh)}\")
  compadd -- \"${items[@]}\"
}
compdef _jsrex jsrex
";

const FISH: &str = "\
complete -c jsrex -f -a '(jsrex complete --line (commandline -cp) --point (commandline -C) --shell fish)'
";
