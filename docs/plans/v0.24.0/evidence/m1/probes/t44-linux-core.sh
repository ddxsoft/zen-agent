#!/bin/sh
# Existing core tests, current source, owned processes and isolated Docker volumes.
set -u
umask 077
cd /workspace
{
  date -u '+%Y-%m-%dT%H:%M:%SZ'
  uname -a
  rustc --version --verbose
  cargo --version
  sha256sum Cargo.lock /probe.sh
} > /evidence/linux-identity.txt 2>&1

run_core() {
  id="$1"
  package="$2"
  target="$3"
  name="$4"
  started="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
  printf 'START %s %s\n' "$id" "$started"
  cargo test --locked --offline -j1 -p "$package" --target-dir /target \
    --test "$target" "$name" -- --exact --nocapture --test-threads=1 \
    > "/evidence/$id.log" 2>&1
  code="$?"
  ended="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
  printf '{"id":"%s","utc_started":"%s","utc_ended":"%s","exit_code":%s,"package":"%s","target":"%s","filter":"%s"}\n' \
    "$id" "$started" "$ended" "$code" "$package" "$target" "$name" \
    > "/evidence/$id.json"
  tail -n 18 "/evidence/$id.log"
  printf 'END %s exit=%s\n' "$id" "$code"
  return "$code"
}

run_core t44-linux-channeld zen-agent-channeld v024_process_lifecycle \
  v024_t44_binary_reconnect_delivery_and_shutdown || exit "$?"
run_core t44-linux-service zen-agent-service channeld_closed_loop_smoke \
  v024_t44_actual_service_persists_authenticated_ingress || exit "$?"
sha256sum /target/debug/zen-agent-channeld /target/debug/zen-agent-service \
  > /evidence/linux-binary-binding.txt
