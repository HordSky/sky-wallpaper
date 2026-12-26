#!/usr/bin/env bash
# Sky Wallpaper — Linux Setup & Installer
#
# Usage:
#   ./install.sh            # Install H.264 / H.265 VA-API codecs (+ install binaries if present next to this script)
#   ./install.sh --codecs   # Install codecs only
#   ./install.sh --app      # Install binaries + desktop entry only (to ~/.local/bin)
#
# Notes:
# - `ffmpeg` is ONLY used during one-time video conversion (0 MB background RAM).
# - Codecs are installed from your distro's official repositories (or RPM Fusion on Fedora).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MODE="${1:-all}"

install_codecs() {
  echo "== Sky Wallpaper Linux Codec Setup (VA-API / H.264 / H.265) =="
  local GPU_INFO=""
  if command -v lspci >/dev/null 2>&1; then
    GPU_INFO="$(lspci -nn | grep -iE 'vga|3d|display' || true)"
  fi
  echo "Detected GPU:"
  echo "${GPU_INFO:-  (lspci not installed)}"
  echo

  if command -v apt-get >/dev/null 2>&1; then
    echo "Detected Debian / Ubuntu / Mint (apt)."
    local PKGS=(ffmpeg curl libva2 libva-drm2 vainfo)
    if echo "$GPU_INFO" | grep -iq 'intel'; then
      PKGS+=(intel-media-va-driver)
    fi
    if echo "$GPU_INFO" | grep -iqE 'amd|radeon|ati'; then
      PKGS+=(mesa-va-drivers)
    fi
    if echo "$GPU_INFO" | grep -iq 'nvidia'; then
      echo "Note: For NVIDIA VA-API hardware decode, also check nvidia-vaapi-driver for your driver branch."
    fi
    echo "Will run: sudo apt-get update && sudo apt-get install -y ${PKGS[*]}"
    read -r -p "Continue? [y/N] " ans
    [[ "$ans" =~ ^[Yy]$ ]] || { echo "Cancelled."; return 0; }
    sudo apt-get update
    sudo apt-get install -y "${PKGS[@]}"

  elif command -v pacman >/dev/null 2>&1; then
    echo "Detected Arch / Manjaro / CachyOS (pacman)."
    local PKGS=(ffmpeg curl libva libva-utils)
    if echo "$GPU_INFO" | grep -iq 'intel'; then
      PKGS+=(intel-media-driver)
    fi
    if echo "$GPU_INFO" | grep -iq 'nvidia'; then
      PKGS+=(libva-nvidia-driver)
    fi
    echo "Will run: sudo pacman -S --needed ${PKGS[*]}"
    read -r -p "Continue? [y/N] " ans
    [[ "$ans" =~ ^[Yy]$ ]] || { echo "Cancelled."; return 0; }
    sudo pacman -S --needed "${PKGS[@]}"

  elif command -v dnf >/dev/null 2>&1; then
    echo "Detected Fedora / RHEL-family (dnf)."
    echo "Fedora does not ship H.264/H.265 codecs in default repos."
    echo "This will enable RPM Fusion Free and install ffmpeg + VA-API drivers."
    read -r -p "Enable RPM Fusion Free and install codecs? [y/N] " ans
    [[ "$ans" =~ ^[Yy]$ ]] || { echo "Cancelled."; return 0; }
    local FEDORA_VER
    FEDORA_VER="$(rpm -E %fedora)"
    sudo dnf install -y \
      "https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-${FEDORA_VER}.noarch.rpm"
    sudo dnf swap -y ffmpeg-free ffmpeg --allowerasing || sudo dnf install -y ffmpeg
    sudo dnf install -y curl libva libva-utils
    if echo "$GPU_INFO" | grep -iqE 'amd|radeon|ati'; then
      sudo dnf swap -y mesa-va-drivers mesa-va-drivers-freeworld || sudo dnf install -y mesa-va-drivers-freeworld
    fi
    if echo "$GPU_INFO" | grep -iq 'intel'; then
      sudo dnf install -y intel-media-driver || true
    fi

  elif command -v zypper >/dev/null 2>&1; then
    echo "Detected openSUSE (zypper)."
    echo "Please enable Packman for full H.264/H.265 support, or install base packages:"
    echo "  sudo zypper install -y ffmpeg curl libva2 libva-utils"
    return 0
  else
    echo "Unsupported package manager. Please install: ffmpeg, curl, libva, vainfo, and your GPU's VA-API driver."
    return 1
  fi

  echo
  echo "== Checking VA-API H.264 / H.265 profiles =="
  if command -v vainfo >/dev/null 2>&1; then
    vainfo 2>&1 | grep -iE 'H264|HEVC|driver version|VA-API' || true
  fi
}

install_app() {
  local BIN_DIR="${XDG_DATA_HOME:-$HOME/.local}/bin"
  [[ "$BIN_DIR" == "$HOME/.local/share/bin" ]] && BIN_DIR="$HOME/.local/bin"
  local APP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
  local FOUND=0

  mkdir -p "$BIN_DIR" "$APP_DIR"
  for bin in rwp-studio rwp-player rwp-pack; do
    if [[ -f "$SCRIPT_DIR/$bin" ]]; then
      install -m 0755 "$SCRIPT_DIR/$bin" "$BIN_DIR/$bin"
      echo "Installed $BIN_DIR/$bin"
      FOUND=1
    fi
  done

  if [[ "$FOUND" -eq 1 && -f "$SCRIPT_DIR/sky-wallpaper.desktop" ]]; then
    install -m 0644 "$SCRIPT_DIR/sky-wallpaper.desktop" "$APP_DIR/sky-wallpaper.desktop"
    sed -i "s|^Exec=.*|Exec=$BIN_DIR/rwp-studio|" "$APP_DIR/sky-wallpaper.desktop"
    echo "Installed desktop entry: $APP_DIR/sky-wallpaper.desktop"
  elif [[ "$FOUND" -eq 0 ]]; then
    echo "No prebuilt binaries found in $SCRIPT_DIR; skipping app install."
  fi
}

case "$MODE" in
  --codecs) install_codecs ;;
  --app)    install_app ;;
  all|*)    install_codecs; echo; install_app ;;
esac

echo "Done!"
