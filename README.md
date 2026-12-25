# akuru (අකුරු)

A lightweight Rust keyboard switcher for Arch Linux/Wayland supporting **English**, **Sinhala (Smart Wijesekara — SLS 1134)**, **German**, and **Spanish** via a single `Super+Space` toggle.

## Features (Phase 1 — Core Engine & CLI)

- **Zero-dependency pure Rust core (`src/lib.rs`)**: Event-driven `Engine::process_key(KeyEvent) -> Action` designed to plug straight into a Wayland `zwp_input_method_v2` daemon (Hyprland).
- **Single `Super+Space` layout cycle**: `EN` → `සි` → `DE` → `ES` → `EN`, flushing pending preedit cleanly on switch.
- **Sinhala Smart Wijesekara (`src/layouts/sinhala.rs`)**:
  - Full 4-layer SLS 1134 keymap (Normal, Shift, AltGr, AltGr+Shift).
  - Visual-order Kombuwa (`ෙ` / `ෛ`) reordering into canonical Unicode (`f l d` → `කො`, `f m \` a` → `ප්‍රේ`).
  - Automatic ZWJ handling for Rakaransaya (`` ` `` → `්‍ර`), Yansaya (`H` → `්‍ය`), Repaya (`~` → `ර්‍`), and Join/Touch conjuncts (`\` / `|`, e.g., `ක්‍ෂ`).
  - Smart standalone vowel composition (`ආ`, `ඇ`, `ඈ`, `ඌ`, `ඎ`, `ඐ`, `ඒ`, `ඓ`, `ඕ`, `ඖ`) and double-press vocalic signs (`DD` → `ෲ`, `AA` → `ෳ`).
  - Step-by-step smart Backspace within the active syllable cluster.
- **German (`src/layouts/german.rs`)**: US-QWERTY base + AltGr (`ä ö ü ß ẞ € „ “`) and `"` dead-key diaeresis.
- **Spanish (`src/layouts/spanish.rs`)**: US-QWERTY base + AltGr (`á é í ó ú ü ñ ¿ ¡ €`) and US-International dead keys (`'`, `~`, `"`).

## Quick Start

```bash
# Run the test suite
cargo test

# Try Smart Wijesekara from the CLI
cargo run -- -l si "fldfyduo"          # කොහොමද
cargo run -- -l si 'Y`S ,xld'          # ශ්‍රී ලංකා
cargo run -- -l de '"uber Stra"se'     # über Straße
cargo run -- -l es "ma~nana 'Arbol"    # mañana Árbol

# Pipe straight to Wayland clipboard
echo -n "fldfyduo" | cargo run -q -- -l si | wl-copy
```

## Roadmap

- [x] **Phase 1**: Pure Rust multi-layout engine (`EN`, `SI` Smart Wijesekara, `DE`, `ES`) + unit tests + CLI
- [ ] **Phase 2**: Font verification (`Abhaya Libre` & `Noto Sans Sinhala`) & clipboard smoke tests
- [ ] **Phase 3**: Pure Rust Wayland daemon (`zwp_input_method_v2`) for Hyprland
- [ ] **Phase 4**: Waybar indicator socket (`EN` / `සි` / `DE` / `ES`) & Arch `PKGBUILD`

## License

GPL-3.0-or-later — see [LICENSE](LICENSE).
