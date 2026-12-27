# LTerm: architektura

| Plik | Za co odpowiada |
|---|---|
| `src/lib.rs` | Argumenty i start `gtk4::Application` |
| `src/terminal/mod.rs` | Sesja PTY na `alacritty_terminal` |
| `src/terminal/shell.rs` | Integracja bash / zsh / fish: znaczniki OSC 133 |
| `src/terminal/tee.rs`, `osc.rs` | Podsłuch strumienia PTY i wyłapywanie granic poleceń |
| `src/terminal/capture.rs` | Wyjście polecenia → tekst z kolorami (Pango) |
| `src/renderer/` | Renderer OpenGL z atlasem glifów |
| `src/agents.rs` | Rozpoznawanie agentów po procesie na pierwszym planie |
| `src/ask.rs` | Przyciski zgody dla Claude Code (hook i gniazdo) |
| `src/input.rs` | Historia, podpowiedzi, uzupełnianie ścieżek |
| `src/ui/window.rs` | Okno, karty, podziały, akcje i skróty |
| `src/ui/sidebar.rs` | Pionowa lista kart |
| `src/ui/pane.rs` | Bloki, pole poleceń, przełączanie na żywy terminal |
| `src/ui/terminal_view.rs` | Widżet terminala: klawiatura, mysz, przewijanie |
| `src/ui/sheet.rs`, `palette.rs`, `preferences.rs` | Karty nakładane na okno |
| `src/ui/style.rs` | CSS z motywu |

## Bloki

Powłoka wysyła `OSC 133;A` (prompt), `;C` (start) i `;D;kod` (koniec). `tee.rs` czyta te znaczniki z tego samego strumienia, który dostaje emulator. Po `;D` wyjście jest renderowane osobnym, niewidocznym emulatorem i trafia do bloku, a żywy terminal jest czyszczony. Polecenie, które kończy się w mniej niż 150 ms, nie przełącza widoku.

## Zgody Claude Code

Funkcja `claude` w powłoce dodaje `--settings` z hookiem `PermissionRequest`, który uruchamia `lterm --claude-hook`. Hook wysyła prośbę gniazdem w `$XDG_RUNTIME_DIR/lterm` i czeka. Przyciski są tylko dla kart, których nie widać; po wejściu w kartę LTerm odpowiada ciszą i pytanie przejmuje Claude Code. „Zezwól” pojawia się tylko, gdy całe polecenie mieści się w karcie. Wyłącznik jest w ustawieniach.

## Ograniczenia

- Ruch tylko na sprężynach (`calcite::motion`), CSS przechodzi wyłącznie kolorem, jak w CrystalDE.
- Polecenie wpisane w ciągu dalszym (niedomknięty cudzysłów) dokańcza się w żywym terminalu.
- Blok trzyma końcówkę wyjścia: do 1000 wierszy, 100 bloków na okienko.
