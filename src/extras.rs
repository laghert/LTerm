//! Logika dodatków bez GTK: ostrzeżenia, dziennik poleceń, snippety, sesja, linki i SSH.

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Od tylu sekund polecenie jest „długie” i warte powiadomienia.
pub const LONG_COMMAND_SECS: u64 = 10;
/// Tyle wpisów trzyma dziennik poleceń.
const LOG_MAX: usize = 3000;

// --- ostrzeżenia ---

/// Dlaczego polecenie wygląda groźnie.
pub fn dangerous(text: &str) -> Option<&'static str> {
    for part in text.split(['\n', ';', '|', '&']) {
        let mut words = part
            .split_whitespace()
            .skip_while(|w| matches!(*w, "sudo" | "doas" | "env" | "nohup"));
        let Some(program) = words.next() else { continue };
        let rest: Vec<&str> = words.collect();
        let flag = |short: char, long: &str| {
            rest.iter().any(|w| {
                *w == long || (w.starts_with('-') && !w.starts_with("--") && w.contains(short))
            })
        };
        match program.rsplit('/').next().unwrap_or(program) {
            "rm" if flag('r', "--recursive") || flag('R', "--recursive") => {
                return Some("usuwa całe katalogi (rm -r)");
            }
            "dd" if rest.iter().any(|w| w.starts_with("of=/dev/")) => {
                return Some("pisze prosto na urządzenie (dd)");
            }
            p if p.starts_with("mkfs") => return Some("formatuje dysk (mkfs)"),
            "git" if rest.first() == Some(&"reset") && rest.contains(&"--hard") => {
                return Some("kasuje niezapisane zmiany (git reset --hard)");
            }
            "git" if rest.first() == Some(&"push") && flag('f', "--force") => {
                return Some("nadpisuje historię na serwerze (git push --force)");
            }
            _ => {}
        }
    }
    None
}

// --- dziennik poleceń ---

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LogEntry {
    pub time: u64,
    pub cmd: String,
    pub cwd: String,
    #[serde(default)]
    pub branch: String,
    pub exit: i32,
}

#[derive(Default)]
pub struct Filter<'a> {
    pub text: &'a str,
    pub cwd: Option<&'a str>,
    pub failed_only: bool,
}

/// Najnowsze na początku. Tekst szuka w poleceniu, katalogu i gałęzi.
pub fn filter_log<'a>(log: &'a [LogEntry], f: &Filter) -> Vec<&'a LogEntry> {
    let text = f.text.to_lowercase();
    log.iter()
        .rev()
        .filter(|e| !f.failed_only || e.exit != 0)
        .filter(|e| f.cwd.is_none_or(|c| e.cwd == c))
        .filter(|e| {
            text.is_empty()
                || [&e.cmd, &e.cwd, &e.branch].iter().any(|s| s.to_lowercase().contains(&text))
        })
        .collect()
}

fn data_file(name: &str) -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("lterm").join(name))
}

pub fn load_log() -> Vec<LogEntry> {
    data_file("commands.jsonl")
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|t| t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

pub fn append_log(entry: &LogEntry) {
    // jak w powłokach: spacja na początku znaczy „nie zapamiętuj”
    if entry.cmd.trim().is_empty() || entry.cmd.starts_with(' ') {
        return;
    }
    let Some(file) = data_file("commands.jsonl") else { return };
    let Ok(line) = serde_json::to_string(entry) else { return };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut entries = load_log();
    if entries.len() >= LOG_MAX * 2 {
        entries.drain(..entries.len() - LOG_MAX);
        let text: String = entries
            .iter()
            .filter_map(|e| serde_json::to_string(e).ok())
            .map(|l| l + "\n")
            .collect();
        let _ = write_private(&file, &text);
    }
    let opened = std::fs::OpenOptions::new().append(true).create(true).mode(0o600).open(&file);
    if let Ok(mut f) = opened {
        let _ = writeln!(f, "{line}");
    }
}

/// Plik tylko dla właściciela: trafiają tu polecenia i ich wyjście.
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(text.as_bytes())
}

// --- snippety ---

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snippet {
    pub name: String,
    pub command: String,
}

#[derive(Default, Serialize, Deserialize)]
struct SnippetFile {
    #[serde(default)]
    snippet: Vec<Snippet>,
}

pub fn snippets_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| ".".into()).join("lterm/snippets.toml")
}

pub fn load_snippets() -> Vec<Snippet> {
    std::fs::read_to_string(snippets_path())
        .ok()
        .and_then(|t| toml::from_str::<SnippetFile>(&t).ok())
        .map(|f| f.snippet)
        .unwrap_or_default()
}

pub fn add_snippet(snippet: Snippet) -> Result<(), String> {
    let path = snippets_path();
    // zepsutego pliku nie nadpisujemy
    let mut file = match std::fs::read_to_string(&path) {
        Ok(t) => toml::from_str::<SnippetFile>(&t).map_err(|e| e.to_string())?,
        Err(_) => SnippetFile::default(),
    };
    file.snippet.retain(|s| s.name != snippet.name);
    file.snippet.push(snippet);
    let text = toml::to_string_pretty(&file).map_err(|e| e.to_string())?;
    write_private(&path, &text).map_err(|e| e.to_string())
}

/// Nazwy parametrów `{{nazwa}}`, bez powtórzeń.
pub fn params(command: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut rest = command;
    while let Some(start) = rest.find("{{") {
        let Some(len) = rest[start + 2..].find("}}") else { break };
        let name = &rest[start + 2..start + 2 + len];
        if !name.is_empty() && !found.iter().any(|f| f == name) {
            found.push(name.to_string());
        }
        rest = &rest[start + 4 + len..];
    }
    found
}

pub fn fill_params(command: &str, values: &[(String, String)]) -> String {
    values
        .iter()
        .fold(command.to_string(), |c, (n, v)| c.replace(&format!("{{{{{n}}}}}"), v))
}

// --- sesja ---

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub cmd: String,
    pub cwd: PathBuf,
    pub meta: String,
    pub plain: String,
    pub markup: String,
    pub failed: bool,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Layout {
    Pane { cwd: PathBuf, blocks: Vec<Block> },
    Split { vertical: bool, a: Box<Layout>, b: Box<Layout> },
}

impl Layout {
    pub fn first_cwd(&self) -> &Path {
        match self {
            Layout::Pane { cwd, .. } => cwd,
            Layout::Split { a, .. } => a.first_cwd(),
        }
    }
}

fn session_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("lterm/session.json"))
}

pub fn save_session(tabs: &[Layout]) {
    if let (Some(file), Ok(text)) = (session_file(), serde_json::to_string(tabs)) {
        let _ = write_private(&file, &text);
    }
}

pub fn load_session() -> Vec<Layout> {
    session_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

// --- linki ---

/// Cel linku dla słowa z wyjścia: adres albo istniejący plik (z numerem wiersza).
pub fn link_target(word: &str, cwd: &Path) -> Option<String> {
    if word.starts_with("http://") || word.starts_with("https://") {
        return Some(word.to_string());
    }
    let mut path = word;
    while let Some((head, tail)) = path.rsplit_once(':') {
        if !tail.chars().all(|c| c.is_ascii_digit()) {
            break;
        }
        path = head;
    }
    if !path.contains('/') && !path.contains('.') {
        return None;
    }
    let full = match path.strip_prefix("~/") {
        Some(rest) => dirs::home_dir()?.join(rest),
        None => cwd.join(path),
    };
    full.is_file().then(|| word.to_string())
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn link_words(text: &str, cwd: &Path, out: &mut String) {
    let edge = |c: char| matches!(c, ',' | ';' | '(' | ')' | '[' | ']' | '\'' | '"' | '<' | '>' | '.' | ':');
    for piece in text.split_inclusive(char::is_whitespace) {
        let word = piece.trim_end();
        let tail = &piece[word.len()..];
        let plain = unescape(word);
        let core = plain
            .trim_start_matches(|c: char| edge(c) && c != '.')
            .trim_end_matches(edge);
        match link_target(core, cwd) {
            Some(target) => {
                let at = plain.find(core).unwrap_or(0);
                out.push_str(&escape(&plain[..at]));
                out.push_str(&format!("<a href=\"{}\">{}</a>", escape(&target), escape(core)));
                out.push_str(&escape(&plain[at + core.len()..]));
            }
            None => out.push_str(word),
        }
        out.push_str(tail);
    }
}

/// Dodaje `<a>` do znaczników Pango, nie ruszając samych znaczników.
pub fn linkify(markup: &str, cwd: &Path) -> String {
    let mut out = String::with_capacity(markup.len());
    let mut rest = markup;
    while !rest.is_empty() {
        let tag = rest.find('<').unwrap_or(rest.len());
        link_words(&rest[..tag], cwd, &mut out);
        rest = &rest[tag..];
        if let Some(end) = rest.find('>') {
            out.push_str(&rest[..=end]);
            rest = &rest[end + 1..];
        } else {
            out.push_str(rest);
            break;
        }
    }
    out
}

/// Polecenie otwierające plik w edytorze na danym wierszu.
pub fn editor_command(template: &str, file: &str, line: Option<u32>) -> Option<Vec<String>> {
    let line = line.unwrap_or(1).to_string();
    // najpierw dzielimy szablon, potem podstawiamy, więc spacje w ścieżce zostają
    let words: Vec<String> = template
        .split_whitespace()
        .map(|w| w.replace("{line}", &line).replace("{file}", file))
        .collect();
    (!words.is_empty() && template.contains("{file}")).then_some(words)
}

// --- SSH ---

/// Nazwa serwera z argumentów `ssh`.
pub fn ssh_host(args: &[String]) -> Option<String> {
    let program = args.first()?.rsplit('/').next()?;
    if program != "ssh" {
        return None;
    }
    let mut rest = args[1..].iter();
    while let Some(a) = rest.next() {
        if let Some(flags) = a.strip_prefix('-') {
            // opcje z osobną wartością
            if flags.len() == 1 && "bcDEeFIiJLlmOopQRSWw".contains(flags) {
                rest.next();
            }
            continue;
        }
        let a = a.strip_prefix("ssh://").unwrap_or(a);
        return Some(a.rsplit('@').next()?.split(['/', ':']).next()?.to_string());
    }
    None
}

pub fn process_args(pid: i32) -> Vec<String> {
    std::fs::read(format!("/proc/{pid}/cmdline"))
        .map(|b| {
            b.split(|&c| c == 0)
                .filter(|s| !s.is_empty())
                .map(|s| String::from_utf8_lossy(s).into_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn warns_only_about_destructive_commands() {
        assert!(dangerous("sudo rm -rf /tmp/x").is_some());
        assert!(dangerous("ls && rm -fr a").is_some());
        assert!(dangerous("git push -f origin main").is_some());
        assert!(dangerous("rm plik.txt").is_none());
        assert!(dangerous("echo rm -rf").is_none());
        assert!(dangerous("git push origin main").is_none());
    }

    #[test]
    fn log_filters() {
        let e = |cmd: &str, cwd: &str, exit| LogEntry { cmd: cmd.into(), cwd: cwd.into(), exit, ..LogEntry::default() };
        let log = [e("ls", "/a", 0), e("make", "/b", 2), e("cargo test", "/a", 1)];
        let got = filter_log(&log, &Filter { failed_only: true, cwd: Some("/a"), text: "CARGO" });
        assert_eq!(got.len(), 1);
        assert_eq!(filter_log(&log, &Filter::default())[0].cmd, "cargo test");
    }

    #[test]
    fn snippet_parameters() {
        let cmd = "scp {{plik}} {{host}}:{{plik}}";
        assert_eq!(params(cmd), ["plik", "host"]);
        assert_eq!(
            fill_params(cmd, &[("plik".into(), "a".into()), ("host".into(), "h".into())]),
            "scp a h:a"
        );
        assert!(params("echo {{").is_empty());
    }

    #[test]
    fn links_skip_tags_and_keep_escaping() {
        let out = linkify("<span foreground='#fff'>see https://x.pl/?a=1&amp;b=2.</span>", Path::new("/"));
        assert_eq!(
            out,
            "<span foreground='#fff'>see <a href=\"https://x.pl/?a=1&amp;b=2\">https://x.pl/?a=1&amp;b=2</a>.</span>"
        );
        assert_eq!(linkify("brak/pliku.rs:3", Path::new("/")), "brak/pliku.rs:3");
    }

    #[test]
    fn editor_and_ssh() {
        assert_eq!(
            editor_command("code -g {file}:{line}", "/a b.rs", Some(7)).unwrap(),
            ["code", "-g", "/a b.rs:7"]
        );
        assert!(editor_command("vim", "a", None).is_none());
        assert_eq!(ssh_host(&words("ssh -p 22 -i key root@srv.pl uptime")).as_deref(), Some("srv.pl"));
        assert_eq!(ssh_host(&words("/usr/bin/ssh -v box")).as_deref(), Some("box"));
        assert_eq!(ssh_host(&words("scp a b")), None);
    }
}
