//! Shell completion script generator for bash, zsh, and PowerShell.

const SUBCOMMANDS: &[&str] = &[
    "init", "doctor", "pack", "run", "fuzz-dma", "sweep",
    "diff", "check", "bisect", "verify", "export", "junit",
    "reset", "history", "report", "completions",
];

pub fn generate(shell: &str) -> Result<String, String> {
    let cmds = SUBCOMMANDS.join(" ");
    match shell.trim().to_ascii_lowercase().as_str() {
        "bash" => Ok(format!(
            r#"_fpga_hil_completions() {{
  local cur="${{COMP_WORDS[COMP_CWORD]}}"
  if [[ ${{COMP_CWORD}} -eq 1 ]]; then
    COMPREPLY=( $(compgen -W "{cmds}" -- "$cur") )
    return 0
  fi
  case "${{COMP_WORDS[1]}}" in
    init|doctor|run|fuzz-dma|sweep|check|bisect)
      COMPREPLY=( $(compgen -W "--board pynq-z2 pynq-zu --host --token --format --config --file" -- "$cur") ) ;;
    *)
      COMPREPLY=( $(compgen -W "--file --out --format --help" -- "$cur") ) ;;
  esac
}}
complete -F _fpga_hil_completions fpga-hil
"#
        )),
        "zsh" => Ok(format!(
            r#"#compdef fpga-hil
_fpga_hil() {{
  local -a cmds
  cmds=({cmds})
  if (( CURRENT == 2 )); then
    _describe 'command' cmds
  else
    _arguments '*:option:(--board --host --token --config --file --out --format --seed --random --all-faults --auto-reset --retries)'
  fi
}}
_fpga_hil "$@"
"#
        )),
        "powershell" | "pwsh" | "ps1" => Ok(format!(
            r#"Register-ArgumentCompleter -Native -CommandName fpga-hil -ScriptBlock {{
  param($wordToComplete, $commandAst, $cursorPosition)
  $cmds = @({})
  $cmds | Where-Object {{ $_ -like "$wordToComplete*" }} | ForEach-Object {{
    [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)
  }}
}}
"#,
            SUBCOMMANDS.iter().map(|c| format!("'{c}'")).collect::<Vec<_>>().join(", ")
        )),
        other => Err(format!("unsupported shell '{other}' (supported: bash, zsh, powershell)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_all_shells() {
        assert!(generate("bash").unwrap().contains("fuzz-dma"));
        assert!(generate("zsh").unwrap().contains("#compdef fpga-hil"));
        assert!(generate("powershell").unwrap().contains("Register-ArgumentCompleter"));
        assert!(generate("fish").is_err());
    }
}
