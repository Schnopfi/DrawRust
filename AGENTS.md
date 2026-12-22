# DrawRust – Projekt-Regeln

## Sprache & Kommunikation
- Antworte knapp auf **Deutsch** mit anklickbaren `file://`-Links zu geänderten Dateien.

## Git & lokale Daten
- Remote nutzt SSH (`git@github.com:Schnopfi/DrawRust.git`); Commit-/Push-Rhythmus folgt der globalen Regel (nach größeren Arbeitsschritten committen, alle paar Commits pushen).
- Lokale Testdateien und Benutzer-Notizbücher (`untitled.draw`, `/home/lukas/DrawRustNotebooks`) **nicht** stagen, committen oder verändern.

## Verifikation vor einem Commit
```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```
- Alle drei Checks müssen ohne Warnungen und Fehler durchlaufen.

## Architektur- & UI-Invarianten
- **Dark Mode (Catppuccin Mocha):** Nur die App-Chrome (Leisten, Dialoge, Tisch-Hintergrund hinter Buch/Rolle) wird dunkel; der **Schreibbereich bleibt papierweiß** und **alle Tinten-/Stiftfarben bleiben unverändert**.
- **UI-Skalierung:** UI-Größen über `src/ui/theme.rs` und die gemeinsamen Chrome-Konstanten (`TITLEBAR_HEIGHT`, `TOOLBAR_HEIGHT`, `TOP_CHROME_HEIGHT`, `STATUSBAR_HEIGHT`, `SIDEBAR_DEFAULT_WIDTH`) anpassen — **nicht** über `egui_ctx.set_zoom_factor`, damit `logical_viewport` ↔ `egui` 1:1 synchron bleiben.
- **Interaktion:** Aktive Auswahlen (importierte Excalidraw-Gruppen, Bilder, Lasso) müssen werkzeugunabhängig durch Ziehen im Auswahlrahmen verschiebbar bleiben; Bilder sind vor Scribble-to-Erase geschützt.

## Performance & Datenspeicherung
- **Rendering:** Striche als kontinuierliches Ribbon mit `TessellatorScratch` tessellieren; GPU-Meshes in `MeshBuffers`-Chunks deutlich unter `max_buffer_size` (256 MiB) halten und Texturen gegen `max_texture_dimension_2d` prüfen.
- **Komplexität:** Bei Auswahl-, Drag-, Scale- und History-Operationen keine `O(N²)`-`Vec::contains`/`.find()`-Schleifen über `doc.strokes` verwenden — stattdessen `HashSet`/`HashMap` oder gecachte Indizes nutzen.
- **Speichern:** `.draw`-Dateien atomar und kompakt streamen (`BufWriter` + `serde_json::to_writer`, kein `to_vec_pretty`). Bilder dedupliciert in `<workspace_root>/.assets/<hash>.png` ablegen (kein Base64 in `.draw`).
- **Excalidraw/Obsidian:** Rekursive Bildersuche mit Ordner-/Datei-Limits absichern; fehlende Bilder sauber überspringen und zählen.
