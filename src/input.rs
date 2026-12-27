//! Logika pola poleceń bez GTK: historia, podpowiedzi, uzupełnianie ścieżek.

use std::path::{Path, PathBuf};

const HISTORY_MAX: usize = 5000;

#[derive(Default)]
pub struct History {
    items: Vec<String>,
    file: Option<PathBuf>,
}

impl History {
    /// Własna historia LTerm, a za pierwszym razem zaczyn z historii powłoki.
    pub fn load() -> Self {
        let file = dirs::data_dir().map(|d| d.join("lterm").join("history"));
        let own = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok());
        let text = own.unwrap_or_else(|| {
            let home = dirs::home_dir().unwrap_or_default();
            [".bash_history", ".zsh_history"]
                .iter()
                .filter_map(|f| std::fs::read(home.join(f)).ok())
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .collect::<Vec<_>>()
                .join("\n")
        });
        let mut h = Self { items: Vec::new(), file: None };
        for line in text.lines() {
            // Rozszerzona historia zsh: ": czas:trwanie;polecenie".
            let line = match line.strip_prefix(": ") {
                Some(rest) => rest.split_once(';').map_or(line, |x| x.1),
                None => line,
            };
            h.push(line);
        }
        h.file = file;
        h
    }

    pub fn push(&mut self, cmd: &str) {
        let cmd = cmd.trim_end();
        // Spacja na początku znaczy „nie zapamiętuj”, jak w powłokach.
        if cmd.is_empty() || cmd.starts_with(' ') || cmd.starts_with('#') {
            return;
        }
        if self.items.last().is_some_and(|l| l == cmd) {
            return;
        }
        self.items.push(cmd.to_string());
        if self.items.len() > HISTORY_MAX {
            self.items.remove(0);
        }
        if let Some(file) = &self.file {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let f = std::fs::OpenOptions::new().append(true).create(true).mode(0o600).open(file);
            if let Ok(mut f) = f {
                let _ = writeln!(f, "{cmd}");
            }
        }
    }

    pub fn items(&self) -> &[String] {
        &self.items
    }

    /// Najświeższe polecenie zaczynające się od `prefix`.
    pub fn suggest(&self, prefix: &str) -> Option<&str> {
        if prefix.is_empty() {
            return None;
        }
        self.items.iter().rev().find(|i| i.len() > prefix.len() && i.starts_with(prefix)).map(String::as_str)
    }
}

/// Uzupełnia ostatnie słowo jako ścieżkę; zwraca cały nowy tekst.
pub fn complete_path(text: &str, cwd: &Path) -> Option<String> {
    let start = text.rfind(' ').map_or(0, |i| i + 1);
    let word = &text[start..];
    if word.is_empty() {
        return None;
    }
    let (dir_part, stem) = match word.rfind('/') {
        Some(i) => word.split_at(i + 1),
        None => ("", word),
    };
    let dir = match dir_part.strip_prefix("~/") {
        Some(rest) => dirs::home_dir()?.join(rest),
        None => cwd.join(dir_part),
    };
    let mut names: Vec<(String, bool)> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().into_string().ok()?;
            (name.starts_with(stem) && (stem.starts_with('.') || !name.starts_with('.')))
                .then(|| (name, e.path().is_dir()))
        })
        .collect();
    names.sort();
    let first = names.first()?.0.clone();
    let mut common = first.len();
    for (n, _) in &names {
        common = first
            .char_indices()
            .zip(n.chars())
            .take_while(|((_, a), b)| a == b)
            .map(|((i, a), _)| i + a.len_utf8())
            .last()
            .unwrap_or(0)
            .min(common);
    }
    let mut done = first[..common].replace(' ', "\\ ");
    if names.len() == 1 {
        done.push(if names[0].1 { '/' } else { ' ' });
    }
    let new = format!("{}{dir_part}{done}", &text[..start]);
    (new != text).then_some(new)
}

/// Gałąź gita dla katalogu, czytana wprost z `.git/HEAD`.
pub fn git_branch(cwd: &Path) -> Option<String> {
    cwd.ancestors().find_map(|dir| {
        let dot = dir.join(".git");
        let git = if dot.is_file() {
            dir.join(std::fs::read_to_string(&dot).ok()?.strip_prefix("gitdir:")?.trim())
        } else {
            dot
        };
        let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
        let head = head.trim();
        Some(match head.strip_prefix("ref: refs/heads/") {
            Some(b) => b.to_string(),
            None => head.chars().take(8).collect(),
        })
    })
}

/// Katalog z `~` zamiast ścieżki domowej.
pub fn short_path(path: &Path) -> String {
    match dirs::home_dir().and_then(|h| path.strip_prefix(&h).ok().map(Path::to_path_buf)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

pub fn duration(d: std::time::Duration) -> String {
    let s = d.as_secs_f64();
    if s < 60.0 {
        format!("{s:.1} s").replace('.', ",")
    } else {
        format!("{} min {} s", d.as_secs() / 60, d.as_secs() % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_common_prefix_and_marks_directories() {
        let t = std::env::temp_dir().join(format!("lterm-test-{}", std::process::id()));
        std::fs::create_dir_all(t.join("źródła")).unwrap();
        std::fs::write(t.join("plik-a"), "").unwrap();
        std::fs::write(t.join("plik-b"), "").unwrap();
        assert_eq!(complete_path("cd ź", &t).as_deref(), Some("cd źródła/"));
        assert_eq!(complete_path("cat p", &t).as_deref(), Some("cat plik-"));
        std::fs::remove_dir_all(t).unwrap();
    }
}
