#!/usr/bin/env bash
# scripts/manual/audio-mic-fetch.sh

PI_HOST="nikto@192.168.42.253"   # adjust if needed
REMOTE_DIR="/tmp"
TMPDIR=$(mktemp -d)
scp -q "${PI_HOST}:${REMOTE_DIR}/voice-*.aac" "$TMPDIR/" 2>/dev/null \
  || { echo "❌  no mic clip files found yet"; exit 1; }

LATEST=$(ls -1t "$TMPDIR"/voice-*.aac | head -n1)
echo "🎤 playing $(basename "$LATEST") ..."
gst-play-1.0 --quiet "$LATEST"
