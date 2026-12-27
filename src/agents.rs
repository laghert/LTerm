//! Rozpoznawanie agentów AI działających na pierwszym planie karty.

use std::path::Path;

const AGENTS: &[(&str, &str)] = &[
    ("claude", "Claude Code"),
    ("opencode", "OpenCode"),
    ("codex", "Codex"),
    ("omp", "Oh My Pi"),
    ("agy", "Antigravity"),
    ("antigravity", "Antigravity"),
    ("grok", "Grok"),
    ("gemini", "Gemini CLI"),
    ("aider", "Aider"),
];

/// Szuka agenta w argumentach procesu (także `node …/claude` i `bun …/opencode`).
pub fn name_from_args(args: &[&str]) -> Option<&'static str> {
    args.iter().take(2).find_map(|a| {
        let file = Path::new(a).file_name()?.to_str()?;
        let file = file.strip_suffix(".js").unwrap_or(file);
        AGENTS.iter().find(|(bin, _)| *bin == file).map(|(_, n)| *n)
    })
}

pub fn detect(pid: i32) -> Option<&'static str> {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let args: Vec<&str> = raw.split(|&b| b == 0).filter_map(|a| std::str::from_utf8(a).ok()).collect();
    name_from_args(&args)
}

/// Pierwszy zainstalowany agent, do przycisku „Zapytaj agenta”.
pub fn installed() -> Option<&'static str> {
    let mut dirs: Vec<_> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    // Sesja graficzna często nie ma w PATH katalogów, do których instalują się agenci.
    if let Some(home) = dirs::home_dir() {
        dirs.extend([".local/bin", ".claude/local", ".opencode/bin", ".bun/bin", ".npm-global/bin"].map(|d| home.join(d)));
    }
    ["claude", "opencode", "codex"].into_iter().find(|bin| dirs.iter().any(|d| d.join(bin).is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_agents_behind_runtimes() {
        assert_eq!(name_from_args(&["claude", "--resume"]), Some("Claude Code"));
        assert_eq!(name_from_args(&["node", "/usr/bin/codex.js"]), Some("Codex"));
        assert_eq!(name_from_args(&["vim", "claude.md"]), None);
    }
}
