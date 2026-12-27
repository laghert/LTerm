//! Integracja z powłoką: wstrzykuje znaczniki OSC 133 bez ruszania plików użytkownika.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

const BASH: &str = r#"[ -f /etc/bash.bashrc ] && . /etc/bash.bashrc
[ -f "$HOME/.bashrc" ] && . "$HOME/.bashrc"
if [ -n "$LTERM_CLAUDE_SETTINGS" ] && ! alias claude >/dev/null 2>&1 && ! declare -F claude >/dev/null; then
    claude() {
        case "$1" in
            agents|auth|config|doctor|install|mcp|plugin|setup-token|update) command claude "$@" ;;
            *) case " $* " in
                   *" --settings"*) command claude "$@" ;;
                   *) command claude --settings "$LTERM_CLAUDE_SETTINGS" "$@" ;;
               esac ;;
        esac
    }
fi
__lterm_first=1
__lterm_precmd() {
    if [ -z "$__lterm_first" ]; then
        printf '\033]133;D;%s\007\033[H\033[2J\033[3J' "$__lterm_status"
    fi
    __lterm_first=
    PS1=''
    PS2=''
    PS0='\[\]'$'\e]133;C\a'
    printf '\033]133;A\007'
}
PROMPT_COMMAND="__lterm_status=\$?${PROMPT_COMMAND:+;$PROMPT_COMMAND};__lterm_precmd"
"#;

const ZSHENV: &str = r#"[ -f "${LTERM_ZDOTDIR:-$HOME}/.zshenv" ] && . "${LTERM_ZDOTDIR:-$HOME}/.zshenv"
"#;

const ZSHRC: &str = r#"ZDOTDIR="${LTERM_ZDOTDIR:-$HOME}"
[ -f "$ZDOTDIR/.zshrc" ] && . "$ZDOTDIR/.zshrc"
if [ -n "$LTERM_CLAUDE_SETTINGS" ] && (( ! $+aliases[claude] && ! $+functions[claude] )); then
    claude() {
        case "$1" in
            agents|auth|config|doctor|install|mcp|plugin|setup-token|update) command claude "$@" ;;
            *) case " $* " in
                   *" --settings"*) command claude "$@" ;;
                   *) command claude --settings "$LTERM_CLAUDE_SETTINGS" "$@" ;;
               esac ;;
        esac
    }
fi
typeset -g __lterm_ran=
__lterm_preexec() { __lterm_ran=1; printf '\033]133;C\007' }
__lterm_precmd() {
    local s=$?
    if [[ -n $__lterm_ran ]]; then printf '\033]133;D;%s\007\033[H\033[2J\033[3J' $s; fi
    __lterm_ran=
    PROMPT=''; RPROMPT=''; PROMPT2=''
    unsetopt prompt_sp
    printf '\033]133;A\007'
}
autoload -Uz add-zsh-hook
add-zsh-hook preexec __lterm_preexec
add-zsh-hook precmd __lterm_precmd
"#;

const FISH: &str = r#"if set -q LTERM_CLAUDE_SETTINGS; and not functions -q claude
    function claude
        switch "$argv[1]"
            case agents auth config doctor install mcp plugin setup-token update
                command claude $argv
            case '*'
                if string match -q -- '--settings*' $argv
                    command claude $argv
                else
                    command claude --settings "$LTERM_CLAUDE_SETTINGS" $argv
                end
        end
    end
end
function fish_prompt; printf '\e]133;A\a'; end
function fish_right_prompt; end
function fish_greeting; end
function __lterm_preexec --on-event fish_preexec; printf '\e]133;C\a'; end
function __lterm_postexec --on-event fish_postexec; printf '\e]133;D;%s\a\e[H\e[2J\e[3J' $status; end
"#;

pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
    pub integrated: bool,
}

fn dir() -> PathBuf {
    dirs::runtime_dir()
        .or_else(dirs::cache_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("lterm")
        .join("shell")
}

fn write(path: &Path, body: &str) -> std::io::Result<String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, body)?;
    Ok(path.to_string_lossy().into_owned())
}

/// Jak uruchomić powłokę, żeby zgłaszała granice poleceń. Nieznana powłoka
/// rusza zwyczajnie i karta działa jak klasyczny terminal.
pub fn prepare(shell: &str, env: &mut HashMap<String, String>) -> Launch {
    let plain = || Launch { program: shell.to_string(), args: Vec::new(), integrated: false };
    let name = Path::new(shell).file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let done = |args: Vec<String>| Launch { program: shell.to_string(), args, integrated: true };
    match name {
        "bash" => match write(&dir().join("bashrc"), BASH) {
            Ok(rc) => done(vec!["--rcfile".into(), rc, "-i".into()]),
            Err(_) => plain(),
        },
        "zsh" => {
            let zdir = dir().join("zsh");
            let ok = write(&zdir.join(".zshenv"), ZSHENV).and(write(&zdir.join(".zshrc"), ZSHRC));
            if ok.is_err() {
                return plain();
            }
            if let Ok(old) = std::env::var("ZDOTDIR") {
                env.insert("LTERM_ZDOTDIR".into(), old);
            }
            env.insert("ZDOTDIR".into(), zdir.to_string_lossy().into_owned());
            done(vec!["-i".into()])
        }
        "fish" => done(vec!["-C".into(), FISH.into()]),
        _ => plain(),
    }
}
