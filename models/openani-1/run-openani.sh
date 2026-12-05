#!/bin/sh
# Portable launcher for the OpenANI-1 motion producer.
DIR="$(cd "$(dirname "$0")" && pwd)"
PYTHON_BIN="${OPENANI_PYTHON:-python3}"
LOG_FILE="${OPENANI_LOG:-$DIR/producer.log}"
exec "$PYTHON_BIN" "$DIR/openani_producer.py" "$@" 2>>"$LOG_FILE"
