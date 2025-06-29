#!/usr/bin/env bash
# scripts/manual/usb-reset.sh

grpcurl \
    -plaintext \
    -import-path ./../../common/proto \
    -proto lesavka.proto \
    -d '{}' \
    64.25.10.31:50051 \
    lesavka.Relay/ResetUsb
