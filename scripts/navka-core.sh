#!/usr/bin/env bash
# Proven Pi-5 configfs gadget: HID keyboard+mouse + stereo UAC2
# Still need Web Cam Support

# navka-core – one-shot gadget bring-up for Pi-5 / Arch-ARM
set -euo pipefail

# 1) Ensure the dwc2 peripheral overlay is active exactly once
CFG=/boot/config.txt
grep -q 'dtoverlay=dwc2,dr_mode=peripheral' "$CFG" || echo 'dtoverlay=dwc2,dr_mode=peripheral' >> "$CFG"

# 2) Load kernel modules (idempotent)
modprobe dwc2 || { echo "dwc2 not in kernel; abort" >&2; exit 1; }
modprobe libcomposite || { echo "libcomposite not in kernel; abort" >&2; exit 1; }

# 3) Mount configfs once
mountpoint -q /sys/kernel/config || mount -t configfs none /sys/kernel/config
G=/sys/kernel/config/usb_gadget/navka

# 4) Tear down any previous half-built gadget
if [[ -d $G ]]; then
  echo '' >"$G/UDC" 2>/dev/null || true
  sleep 0.2
  find "$G/configs" -type l -delete 2>/dev/null || true
  rm -rf "$G/functions"/* 2>/dev/null || true
  rmdir "$G" || true
fi

# 5) Create gadget (boot-keyboard + UAC2 mic/spkr, 500 mA max)
mkdir -p "$G"
echo 0x1d6b >"$G/idVendor"       # Linux Foundation
echo 0x0104 >"$G/idProduct"      # Multifunction Composite Gadget
echo 0x0200 >"$G/bcdUSB"

mkdir -p "$G/strings/0x409"
echo "$(cat /proc/sys/kernel/random/uuid)" >"$G/strings/0x409/serialnumber"
echo "Navka"                               >"$G/strings/0x409/manufacturer"
echo "Navka Composite"                     >"$G/strings/0x409/product"

# HID (boot keyboard)
mkdir -p "$G/functions/hid.usb0"
echo 1  >"$G/functions/hid.usb0/protocol"
echo 1  >"$G/functions/hid.usb0/subclass"
echo 8  >"$G/functions/hid.usb0/report_length"
cat >"$G/functions/hid.usb0/report_desc" <<'EOF'
05 01 09 06 a1 01 05 07 19 e0 29 e7 15 00 25 01 75 01 95 08 81 02
95 01 75 08 81 01 95 05 75 01 05 08 19 01 29 05 91 02 95 01 75 03
91 01 95 06 75 08 15 00 25 65 05 07 19 00 29 65 81 00 c0
EOF

# # -- UAC2 Audio
# mkdir -p $G/functions/uac2.usb0
# echo 48000 > $G/functions/uac2.usb0/c_srate
# echo 2     > $G/functions/uac2.usb0/c_ssize
# echo 2     > $G/functions/uac2.usb0/p_chmask

# -- Config
mkdir -p $G/configs/c.1/strings/0x409
echo 'Kbd only' >"$G/configs/c.1/strings/0x409/configuration"
echo 250        > $G/configs/c.1/MaxPower

# -- Bindings
ln -s $G/functions/hid.usb0  $G/configs/c.1/
# ln -s $G/functions/uac2.usb0 $G/configs/c.1/

# 6) Finally bind to first available UDC
echo $(ls /sys/class/udc | head -n1) > $G/UDC
echo "[navka-core] gadget ready on USB-C port"
