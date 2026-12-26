#!/usr/bin/env bash
# Sky Wallpaper — Linux dependency setup (H.264 / H.265 hardware decode via VA-API)
#
# Notes:
# - `ffmpeg` is ONLY used during one-time video conversion (0 MB background RAM).
# - Playback uses `libva` (VA-API) directly with DMA-BUF on Wayland (wlr-layer-shell).
# - This script installs codecs from your distro's official repositories (or RPM Fusion on Fedora).
set -euo pipefail

echo "== Sky Wallpaper Linux Codec Setup (VA-API / H.264 / H.265) =="

detect_gpu() {
  if command -v lspci >/dev/null 2>&1; then
    lspci -nn | grep -iE 'vga|3d|display' || true
  fi
}

GPU_INFO="$(detect_gpu)"
echo "Detected GPU:"
echo "${GPU_INFO:-  (lspci not installed)}"
echo

if command -v apt-get >/dev/null 2>&1; then
  echo "Detected Debian / Ubuntu / Mint (apt)."
  PKGS=(ffmpeg libva2 libva-drm2 vainfo)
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
  [[ "$ans" =~ ^[Yy]$ ]] || { echo "Cancelled."; exit 0; }
  sudo apt-get update
  sudo apt-get install -y "${PKGS[@]}"

elif command -v pacman >/dev/null 2>&1; then
  echo "Detected Arch / Manjaro / CachyOS (pacman)."
  PKGS=(ffmpeg libva libva-utils)
  if echo "$GPU_INFO" | grep -iq 'intel'; then
    PKGS+=(intel-media-driver)
  fi
  if echo "$GPU_INFO" | grep -iq 'nvidia'; then
    PKGS+=(libva-nvidia-driver)
  fi
  echo "Will run: sudo pacman -S --needed ${PKGS[*]}"
  read -r -p "Continue? [y/N] " ans
  [[ "$ans" =~ ^[Yy]$ ]] || { echo "Cancelled."; exit 0; }
  sudo pacman -S --needed "${PKGS[@]}"

elif command -v dnf >/dev/null 2>&1; then
  echo "Detected Fedora / RHEL-family (dnf)."
  echo "Fedora does not ship H.264/H.265 codecs in default repos."
  echo "This will enable RPM Fusion Free and install ffmpeg + VA-API drivers."
  read -r -p "Enable RPM Fusion Free and install codecs? [y/N] " ans
  [[ "$ans" =~ ^[Yy]$ ]] || { echo "Cancelled."; exit 0; }
  FEDORA_VER="$(rpm -E %fedora)"
  sudo dnf install -y \
    "https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-${FEDORA_VER}.noarch.rpm"
  sudo dnf swap -y ffmpeg-free ffmpeg --allowerasing || sudo dnf install -y ffmpeg
  sudo dnf install -y libva libva-utils
  if echo "$GPU_INFO" | grep -iqE 'amd|radeon|ati'; then
    sudo dnf swap -y mesa-va-drivers mesa-va-drivers-freeworld || sudo dnf install -y mesa-va-drivers-freeworld
  fi
  if echo "$GPU_INFO" | grep -iq 'intel'; then
    sudo dnf install -y intel-media-driver || true
  fi

elif command -v zypper >/dev/null 2>&1; then
  echo "Detected openSUSE (zypper)."
  echo "Please enable Packman for full H.264/H.265 support, or install base packages:"
  echo "  sudo zypper install -y ffmpeg libva2 libva-utils"
  exit 0
else
  echo "Unsupported package manager. Please install: ffmpeg, libva, vainfo, and your GPU's VA-API driver."
  exit 1
fi

echo
echo "== Checking VA-API H.264 / H.265 profiles =="
if command -v vainfo >/dev/null 2>&1; then
  vainfo 2>&1 | grep -iE 'H264|HEVC|driver version|VA-API' || true
else
  echo "vainfo not found; skipping profile check."
fi
echo "Done!"
