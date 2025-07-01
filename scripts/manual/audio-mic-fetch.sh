#!/usr/bin/env bash
# scripts/manual/audio-clip-fetch.sh

# Pull & play the most recent 1 s AAC clip from lesavka‑server
PI_HOST="nikto@192.168.42.253"   # adjust
REMOTE_DIR="/tmp"
DEST="$(mktemp -u).aac"

scp "${PI_HOST}:${REMOTE_DIR}/ear-*.aac" "$DEST" 2>/dev/null \
  || { echo "❌ no clip files yet"; exit 1; }

LATEST=$(ls -1t ear-*.aac | head -n1)
echo "🎧 playing ${LATEST} ..."
gst-play-1.0 --quiet "${LATEST}"
