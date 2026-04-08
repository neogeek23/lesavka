#!/usr/bin/env bash
# scripts/install/client.sh - install and setup all client related apps and environments
set -euo pipefail

ORIG_USER=${SUDO_USER:-$(id -un)}
SCRIPT_DIR=$(cd -- "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO_ROOT=$(git -C "$SCRIPT_DIR/.." rev-parse --show-toplevel 2>/dev/null || true)

# 1. packages (Arch)
sudo pacman -Syq --needed --noconfirm \
  git rustup protobuf gcc clang evtest base-devel \
  gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad gst-plugins-ugly gst-libav \
  pipewire pipewire-pulse \
  wmctrl qt6-tools wl-clipboard xclip xsel

ensure_yay() {
  if command -v yay >/dev/null 2>&1; then
    if sudo -u "$ORIG_USER" yay --version >/dev/null 2>&1; then
      return
    fi
  fi
  sudo -u "$ORIG_USER" bash -c 'rm -rf /tmp/yay &&
    cd /tmp && git clone --depth 1 https://aur.archlinux.org/yay.git &&
    cd yay && makepkg -si --noconfirm'
}

# 1b. grpcurl (prefer repo package; fallback to AUR if needed)
if sudo pacman -Si grpcurl >/dev/null 2>&1; then
  sudo pacman -Syq --needed --noconfirm grpcurl
else
  ensure_yay
  sudo -u "$ORIG_USER" yay -S --needed --noconfirm grpcurl-bin
fi

# 1c. input access
sudo usermod -aG input "$ORIG_USER"

# 2. Rust tool-chain for both root & user
sudo rustup default stable
sudo -u "$ORIG_USER" rustup default stable

# 3. clone / update into a user-writable dir (or use local repo if present)
USER_HOME=$(getent passwd "$ORIG_USER" | cut -d: -f6)
if [[ -n ${REPO_ROOT:-} && -d $REPO_ROOT/.git ]]; then
  SRC="$REPO_ROOT"
  echo "==> 3. Using local repo at $SRC"
else
  SRC="$USER_HOME/.local/src/lesavka"
  sudo -u "$ORIG_USER" mkdir -p "$(dirname "$SRC")"
  if [[ -d $SRC/.git ]]; then
    sudo -u "$ORIG_USER" git -C "$SRC" pull --ff-only
  else
    sudo -u "$ORIG_USER" git clone "$PWD" "$SRC"
  fi
fi

# 4. build
sudo -u "$ORIG_USER" bash -c "cd '$SRC/client' && cargo clean && cargo build --release"

# 5. install binary
sudo install -Dm755 "$SRC/client/target/release/lesavka-client" /usr/local/bin/lesavka-client

# 6. systemd service for system scope: /etc/systemd/system/lesavka-client.service
sudo tee /etc/systemd/system/lesavka-client.service >/dev/null <<'EOF'
[Unit]
Description=Lesavka Client
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=root
Group=root

Environment=RUST_LOG=debug
Environment=LESAVKA_DEV_MODE=1
Environment=LESAVKA_SERVER_ADDR=http://38.28.125.112:50051

ExecStart=/usr/local/bin/lesavka-client
Restart=no

[Install]
WantedBy=default.target
EOF

# 7. Call the *user* instance inside the caller’s session
sudo systemctl daemon-reload
sudo systemctl enable --now lesavka-client.service
sudo systemctl restart lesavka-client || true

echo "✅ lesavka-client installed to /usr/local/bin/lesavka-client"
echo "➡️  Run: /usr/local/bin/lesavka-client (set LESAVKA_SERVER_ADDR as needed)"
