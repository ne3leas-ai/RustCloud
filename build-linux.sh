#!/usr/bin/env bash
set -euo pipefail

if ! command -v cargo >/dev/null 2>&1; then
  echo "Rust (cargo) не найден. Установите: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
  exit 1
fi

echo "Подсказка по системным пакетам Linux (если сборка пожалуется на ALSA/X11/Wayland):"
echo "  Ubuntu/Debian: sudo apt install libasound2-dev libx11-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev pkg-config libglib2.0-dev libgdk-pixbuf-2.0-dev libcairo2-dev libpango1.0-dev libatk1.0-dev libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev"
echo "  Arch Linux:    sudo pacman -S alsa-lib libx11 libxcb libxkbcommon wayland mesa pkgconf"
echo "  Fedora:        sudo dnf install alsa-lib-devel libX11-devel libxcb-devel libxkbcommon-devel wayland-devel mesa-libGL-devel pkgconf"
echo ""
echo "Сборка RustCloud (release)..."
cargo build --release

ls -lh target/release/rustcloud
echo "Готово! Запуск: ./target/release/rustcloud"
