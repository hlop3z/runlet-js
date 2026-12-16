#!/usr/bin/env bash

DIR="$1"

SCRIPT_FILE="tests/$DIR/script.js"
CONTEXT_FILE="tests/$DIR/context.json"
CONFIG_FILE="tests/$DIR/secrets.json"

# Include the per-test config block only if the test dir provides one.
# Capabilities are opt-in: the global is injected only when its config is
# present, so a missing secrets.json => `$std.http`/`$std.s3` is undefined.
# `http` (allowed_hosts), `s3`, and `sys` take request-side config, which is
# why this file can hold secrets and stays gitignored.
if [ -f "$CONFIG_FILE" ]; then
  CONFIG_JSON="$(cat "$CONFIG_FILE")"
else
  CONFIG_JSON='{}'
fi

curl -X POST http://localhost:4172/execute \
  -H "Content-Type: application/json" \
  -d "$(jq -n \
    --arg script "$(cat "$SCRIPT_FILE")" \
    --argjson context "$(cat "$CONTEXT_FILE")" \
    --argjson config "$CONFIG_JSON" \
    '{script: $script, context: $context, config: $config}'
  )"
