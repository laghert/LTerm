//! Prośby Claude Code o zgodę. Hook `PermissionRequest` (ten sam plik wykonywalny
//! z `--claude-hook`) pyta przez gniazdo i czeka na odpowiedź na tym samym połączeniu,
//! więc nikt inny nie może odpowiedzieć za użytkownika.

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver};

/// Tyle znaków i wierszy mieści karta. Dłuższej prośby nie da się zatwierdzić z paska.
const MAX_CHARS: usize = 160;
const MAX_LINES: usize = 4;
const MAX_REQUEST: u64 = 1 << 20;

pub struct Ask {
    /// Numer okienka (`LTERM_PANE`), z którego przyszła prośba.
    pub pane: u32,
    pub text: String,
    /// Całą treść widać, więc wolno pokazać „Zezwól”.
    pub complete: bool,
    stream: UnixStream,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Allow,
    Deny,
    /// Niech Claude Code zapyta sam, w terminalu.
    Skip,
}

struct Server {
    socket: PathBuf,
    settings: PathBuf,
}

static SERVER: OnceLock<Server> = OnceLock::new();

thread_local! {
    static INCOMING: RefCell<Option<Receiver<(u32, String, bool, UnixStream)>>> = const { RefCell::new(None) };
    static PENDING: RefCell<Vec<Ask>> = const { RefCell::new(Vec::new()) };
}

/// Treść karty i czy jest pełna.
pub fn describe(tool: &str, input: &serde_json::Value) -> (String, bool) {
    let field = |k: &str| input.get(k).and_then(|v| v.as_str());
    let (body, shows_all) = match (tool, field("command"), field("file_path")) {
        ("Bash", Some(cmd), _) => (cmd.to_string(), true),
        // Przy zmianie pliku sama ścieżka nie mówi, co się zmieni.
        ("Read", _, Some(path)) => (format!("Read {path}"), true),
        (_, _, Some(path)) => (format!("{tool} {path}"), false),
        _ => (tool.to_string(), false),
    };
    // Znaki sterujące i zmiany kierunku pisma mogłyby ukryć część polecenia.
    let hidden = |c: char| (c.is_control() && c != '\n') || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let clean: String = body.chars().filter(|&c| !hidden(c)).collect();
    let fits = clean == body && body.chars().count() <= MAX_CHARS && body.lines().count() <= MAX_LINES;
    let shown = if fits {
        clean
    } else {
        let mut s: String = clean.lines().take(MAX_LINES).collect::<Vec<_>>().join("\n").chars().take(MAX_CHARS).collect();
        s.push('…');
        s
    };
    (shown, shows_all && fits)
}

fn accept(stream: UnixStream) -> Option<(u32, String, bool, UnixStream)> {
    stream.set_read_timeout(Some(std::time::Duration::from_secs(2))).ok()?;
    let mut line = String::new();
    BufReader::new((&stream).take(MAX_REQUEST)).read_line(&mut line).ok()?;
    let msg: serde_json::Value = serde_json::from_str(&line).ok()?;
    let pane = msg.get("pane")?.as_u64()? as u32;
    let req = msg.get("request")?;
    let tool = req.get("tool_name")?.as_str()?;
    let (text, complete) = describe(tool, req.get("tool_input").unwrap_or(&serde_json::Value::Null));
    stream.set_nonblocking(true).ok()?;
    Some((pane, text, complete, stream))
}

/// Uruchamia gniazdo i pisze plik ustawień z hookiem. Raz na proces, w wątku GTK.
pub fn start() {
    let Some(base) = dirs::runtime_dir() else { return };
    let dir = base.join("lterm");
    let pid = std::process::id();
    let socket = dir.join(format!("ask-{pid}.sock"));
    let settings = dir.join(format!("claude-{pid}.json"));
    let Ok(exe) = std::env::current_exe() else { return };
    let command = format!("'{}' --claude-hook", exe.to_string_lossy().replace('\'', "'\\''"));
    let json = serde_json::json!({ "hooks": { "PermissionRequest": [
        { "hooks": [ { "type": "command", "command": command, "timeout": 600 } ] }
    ] } });
    let ready = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)))
        .and_then(|()| std::fs::write(&settings, json.to_string()))
        .and_then(|()| {
            let _ = std::fs::remove_file(&socket);
            UnixListener::bind(&socket)
        });
    let listener = match ready {
        Ok(l) => l,
        Err(e) => {
            log::warn!("Przyciski zgody niedostępne: {e}");
            return;
        }
    };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if let Some(ask) = accept(stream) {
                if tx.send(ask).is_err() {
                    return;
                }
            }
        }
    });
    INCOMING.set(Some(rx));
    let _ = SERVER.set(Server { socket, settings });
}

pub fn stop() {
    if let Some(s) = SERVER.get() {
        let _ = std::fs::remove_file(&s.socket);
        let _ = std::fs::remove_file(&s.settings);
    }
}

/// Zmienne dla powłoki w okienku `pane`.
pub fn env(pane: u32, buttons: bool) -> Vec<(String, String)> {
    let Some(s) = SERVER.get().filter(|_| buttons) else { return Vec::new() };
    vec![
        ("LTERM_PANE".into(), pane.to_string()),
        ("LTERM_ASK_SOCKET".into(), s.socket.to_string_lossy().into_owned()),
        ("LTERM_CLAUDE_SETTINGS".into(), s.settings.to_string_lossy().into_owned()),
    ]
}

/// Żywe prośby: (okienko, treść, czy pełna).
pub fn pending() -> Vec<(u32, String, bool)> {
    PENDING.with_borrow_mut(|pending| {
        INCOMING.with_borrow(|rx| {
            if let Some(rx) = rx {
                while let Ok((pane, text, complete, stream)) = rx.try_recv() {
                    pending.push(Ask { pane, text, complete, stream });
                }
            }
        });
        // Koniec strumienia: hook zniknął, bo ktoś odpowiedział w terminalu albo Claude się zamknął.
        pending.retain_mut(|a| !matches!(a.stream.read(&mut [0; 1]), Ok(0)));
        pending.iter().map(|a| (a.pane, a.text.clone(), a.complete)).collect()
    })
}

/// Odpowiada na najstarszą prośbę z okienka. `shown` chroni przed zgodą na inną
/// treść niż ta, którą użytkownik widział.
pub fn answer(pane: u32, shown: Option<&str>, answer: Answer) {
    PENDING.with_borrow_mut(|pending| {
        let Some(i) = pending.iter().position(|a| a.pane == pane) else { return };
        if shown.is_some_and(|s| s != pending[i].text) || (answer == Answer::Allow && !pending[i].complete) {
            return;
        }
        let mut ask = pending.remove(i);
        let word: &[u8] = match answer {
            Answer::Allow => b"allow\n",
            Answer::Deny => b"deny\n",
            Answer::Skip => b"skip\n",
        };
        let _ = ask.stream.write_all(word);
    });
}

fn decision(word: &str) -> Option<String> {
    let decision = match word {
        "allow" => serde_json::json!({ "behavior": "allow" }),
        "deny" => serde_json::json!({ "behavior": "deny", "message": "Odrzucone przyciskiem w LTerm." }),
        _ => return None,
    };
    Some(serde_json::json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } }).to_string())
}

/// Strona hooka. Każdy błąd kończy się ciszą, czyli zwykłym pytaniem w Claude Code.
pub fn run_hook() {
    let ask = || -> Option<String> {
        let pane: u32 = std::env::var("LTERM_PANE").ok()?.parse().ok()?;
        let mut input = String::new();
        std::io::stdin().take(MAX_REQUEST / 2).read_to_string(&mut input).ok()?;
        let request: serde_json::Value = serde_json::from_str(&input).ok()?;
        let mut stream = UnixStream::connect(std::env::var_os("LTERM_ASK_SOCKET")?).ok()?;
        let msg = serde_json::json!({ "pane": pane, "request": request });
        writeln!(stream, "{msg}").ok()?;
        let mut reply = String::new();
        BufReader::new(stream).read_line(&mut reply).ok()?;
        decision(reply.trim())
    };
    if let Some(out) = ask() {
        println!("{out}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_fully_visible_command_can_be_allowed() {
        assert_eq!(describe("Bash", &json!({"command": "cargo test"})), ("cargo test".into(), true));
        let long = format!("echo ok {}; rm -rf ~", " ".repeat(300));
        assert!(!describe("Bash", &json!({ "command": long })).1);
        assert!(!describe("Bash", &json!({"command": "ls\u{202e}x"})).1);
        assert!(!describe("Edit", &json!({"file_path": "/a"})).1);
    }

    #[test]
    fn skip_prints_nothing() {
        assert!(decision("skip").is_none());
        assert!(decision("allow").unwrap().contains(r#""behavior":"allow""#));
    }
}
