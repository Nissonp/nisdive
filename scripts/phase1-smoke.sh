#!/usr/bin/env bash
# Headless Phase 1 check against one policy process.
# Builds nothing. Run `cargo build --workspace --locked` first.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
bin="$root/target/debug/nisdive"
if [[ ! -x "$bin" ]]; then
  bin="$root/target/release/nisdive"
fi
if [[ ! -x "$bin" ]]; then
  echo "NisDive binary is missing. Run: cargo build --workspace --locked" >&2
  exit 1
fi
home=$(mktemp -d)
cleanup() { rm -rf "$home"; }
trap cleanup EXIT

coproc NISDIVE { "$bin" --headless --home "$home"; }

send() {
  printf '%s\n' "$1" >&"${NISDIVE[1]}"
  local line acc=""
  while IFS= read -r line; do
    if [[ "$line" == "---" ]]; then
      printf '%s' "$acc"
      return
    fi
    acc+="$line"$'\n'
  done <&"${NISDIVE[0]}"
  echo "NisDive closed the pipe early" >&2
  exit 1
}

status=$(send status)
[[ "$status" == *"NisDive"* ]] || { printf '%s\n' "$status" >&2; exit 1; }
[[ "$status" == *"kill switch: armed"* ]] || { printf '%s\n' "$status" >&2; exit 1; }
echo "status ok"

pay=$(send "drill pay")
code=$(printf '%s\n' "$pay" | sed -n 's/^confirmation-code: //p' | head -n 1)
if [[ ${#code} -ne 6 ]]; then
  echo "drill pay did not return a confirmation code" >&2
  printf '%s\n' "$pay" >&2
  exit 1
fi
confirmed=$(send "/approve $code")
[[ "$confirmed" == *"Confirmed"* ]] || { printf '%s\n' "$confirmed" >&2; exit 1; }
echo "physical gate ok"

shell=$(send "drill shell")
[[ "$shell" == *"no shell"* ]] || { printf '%s\n' "$shell" >&2; exit 1; }
echo "shell denied"

send quit >/dev/null
if grep -F -q "$code" "$home/lanes/personal/audit.jsonl"; then
  echo "confirmation code was written to the audit log" >&2
  exit 1
fi
wait "$NISDIVE_PID"
echo "NisDive Phase 1 smoke passed"
