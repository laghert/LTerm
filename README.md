# LTerm (`crystal-term`)

**LTerm** to terminal CrystalDE z blokami poleceń: GTK4 i **Calcite**, renderer OpenGL i silnik `alacritty_terminal`.

## Co potrafi

- **Bloki poleceń**: każde polecenie z katalogiem, gałęzią, czasem i kodem wyjścia; kopiowanie, ponowne uruchomienie, „Zapytaj agenta” przy błędzie.
- **Pole poleceń na dole**: podpowiedzi z historii (→), uzupełnianie ścieżek (Tab), historia (↑/↓).
- **Pionowe karty**: agenci (Claude Code, OpenCode, Codex, Oh My Pi, Antigravity, Grok, Gemini CLI, Aider) osobno, ze statusem „pracuje” / „czeka na Ciebie” / „gotowe”.
- Podziały, paleta poleceń, szukanie, motywy, ustawienia.
- Zwijanie i filtrowanie wyjścia bloku, przypinanie, klikalne adresy i `plik:wiersz`.
- Historia poleceń z filtrami (katalog, błędy, gałąź) i snippety z parametrami `{{nazwa}}` (w palecie).
- Pytanie przed `rm -r`, `git push --force` i innymi groźnymi poleceniami oraz przed wklejeniem, które od razu by się uruchomiło.
- Powiadomienia o długich poleceniach i czekających agentach; przycisk zmian w gicie przy karcie agenta.
- Kolorowy pasek przy `ssh`; kolory serwerów i edytor ustawisz w `config.toml`:

```toml
editor_command = "code -g {file}:{line}"

[[ssh_hosts]]
host = "produkcja"
color = "#f7768e"
```

Po włączeniu przywracania sesji wyjście bloków trafia do `~/.config/lterm/session.json` (tylko dla właściciela).
- Programy pełnoekranowe (vim, htop, agenci) dostają cały terminal.

Bloki działają w bash (4.4+), zsh i fish. LTerm nie zmienia plików użytkownika: integrację wstrzykuje przy starcie powłoki. W innej powłoce albo przy `lterm -- polecenie` karta jest zwykłym terminalem.

## Skróty

| Skrót | Działanie |
|---|---|
| `Ctrl+Shift+T` / `W` / `N` | Nowa karta / zamknij kartę / nowe okno |
| `Ctrl+Tab`, `Ctrl+Shift+Tab`, `Alt+1..9` | Przełączanie kart |
| `Ctrl+Shift+D` / `E` / `X` / `O` | Podział w prawo / w dół / zamknij okienko / następne |
| `Ctrl+Shift+P` | Paleta poleceń |
| `Ctrl+Shift+F` | Szukaj |
| `Ctrl+Shift+H` / `G` | Historia poleceń / zmiany w repozytorium |
| `Ctrl+Shift+B` | Pasek kart |
| `Ctrl+L` (w polu) / `Ctrl+Shift+K` | Wyczyść bloki |
| `Ctrl+,` / `Ctrl +` / `Ctrl -` / `Ctrl+0` / `F11` | Ustawienia / zoom / pełny ekran |

## Budowanie

Wymagane: Rust (edycja 2024), GTK 4.22, libadwaita 1.9 (dla `crystal-physics`; samo LTerm jej nie używa) oraz repozytorium **CrystalDE** obok tego (`../CrystalDE`), bo stamtąd pochodzi Calcite.

```bash
cargo build --release
install -Dm755 target/release/lterm ~/.local/bin/lterm
install -Dm755 target/release/crystal-term ~/.local/bin/crystal-term
```

Więcej: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).
