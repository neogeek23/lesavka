#!/usr/bin/env bash
# scripts/manual/usb-reset.sh

grpcurl \
    -plaintext \
    -import-path ./../../common/proto \
    -proto lesavka.proto \
    -d '{}' \
    192.168.42.253:50051 \
    lesavka.Relay/ResetUsb
