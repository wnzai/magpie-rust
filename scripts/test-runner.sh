#!/bin/sh
case "$1" in
    */deps/*|*/build/*/out/*) exec python3 -I "$(dirname "$0")/test_sandbox.py" --harness "$@" ;;
    *) exec "$@" ;;
esac
