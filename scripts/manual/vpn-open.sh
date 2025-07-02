#!/usr/bin/env bash
# scripts/manual/vpn-open.sh

here=$(pwd)
cd /home/brad/cyberghost
sudo openvpn --config openvpn.ovpn
cd $here
