# akuru (අකුරු)

A lightweight Rust keyboard switcher for Arch Linux / Hyprland (Wayland) supporting **English (`EN`)**, **Sinhala Smart Wijesekara (`සි`)**, **German (`DE`)**, and **Spanish (`ES`)** via a single `Super+Space` toggle and a live Waybar indicator.

## Features

- **4 built-in layouts in one cycle**: `EN` → `සි` → `DE` → `ES` → `EN` (English is default; keyboard grab is released in `EN` mode for zero latency).
- **Native Wayland IME (`akuru daemon`)**: Uses `zwp_input_method_v2` + `zwp_virtual_keyboard_v1` + `libxkbcommon`—no Fcitx5 or IBus required.
- **Zero-polling Waybar indicator (`akuru waybar`)**: Streams live JSON over `$XDG_RUNTIME_DIR/akuru.sock` with click-to-toggle support.
- **Sinhala Smart Wijesekara (`src/layouts/sinhala.rs`)**:
  - Complete 4-layer SLS 1134 keymap (Normal, Shift, AltGr, AltGr+Shift).
  - Visual-order Kombuwa (`f` → `ෙ`, `ff` → `ෛ`) reordering into canonical Unicode (`fld` → `කො`, ``fm`a`` → `ප්‍රේ`).
  - Automatic ZWJ for Rakaransaya (`` ` `` → `්‍ර`), Yansaya (`H` → `්‍ය`), Repaya (`~` → `ර්‍`), and Join/Touch conjuncts (`\` / `|`, e.g., `fl\Ia` → `ක්‍ෂේ`).
  - Smart standalone vowel composition (`ආ`, `ඇ`, `ඈ`, `ඌ`, `ඎ`, `ඐ`, `ඒ`, `ඓ`, `ඕ`, `ඖ`), `DD` → `ෲ`, `AA` → `ෳ`, Sanyaka (`RightAlt+o/./v/c`), and step-by-step smart Backspace.
- **German (`DE`)**: US-QWERTY base + `RightAlt` (`ä ö ü ß ẞ € „ “`) and `"` dead-key diaeresis.
- **Spanish (`ES`)**: US-QWERTY base + `RightAlt` (`á é í ó ú ü ñ ¿ ¡ €`) and dead keys (`'`, `~`, `"`).

## Install on Arch Linux

### Option A: Build with `makepkg` (Pacman package)

```bash
cd packaging/arch
makepkg -si
```

*(Note: when publishing to AUR after pushing the `v0.1.0` tag, replace `SKIP` in `packaging/arch/PKGBUILD` by running `updpkgsums`.)*

### Option B: Install directly with Cargo

Make sure `libxkbcommon`, `wayland`, and a Sinhala Unicode font are installed:

```bash
sudo pacman -S libxkbcommon wayland noto-fonts
cargo install --path .
```

*(Optional: drop `AbhayaLibre-*.ttf` from Google Fonts into `~/.local/share/fonts/` and run `fc-cache -fv`.)*

## Hyprland Setup (`~/.config/hypr/hyprland.conf`)

```ini
exec-once = akuru daemon
bind = SUPER, SPACE, exec, akuru toggle
```

> **Note:** Make sure no other input method daemon (`fcitx5` or `ibus-daemon`) is running at the same time, since Wayland only allows one `zwp_input_method_v2` client per seat.

## Waybar Setup

Add `"custom/akuru"` to your `modules-right` in `~/.config/waybar/config.jsonc`:

```jsonc
"custom/akuru": {
    "exec": "akuru waybar",
    "return-type": "json",
    "on-click": "akuru toggle",
    "on-click-right": "akuru set en",
    "format": "{}",
    "tooltip": true
}
```

And style each layout in `~/.config/waybar/style.css`:

```css
#custom-akuru {
    padding: 0 10px;
    font-weight: bold;
}
#custom-akuru.si { color: #f9e2af; }
#custom-akuru.de { color: #a6e3a1; }
#custom-akuru.es { color: #f38ba8; }
#custom-akuru.offline { opacity: 0.5; }
```

## CLI Quick Test

```bash
cargo test
akuru -l si "fldfyduo"          # කොහොමද
akuru -l si 'Y`S ,xld'          # ශ්‍රී ලංකා
akuru -l de '"uber Stra"se'     # über Straße
akuru -l es "ma~nana 'Arbol"    # mañana Árbol
```

## License

GPL-3.0-or-later — see [LICENSE](LICENSE).
