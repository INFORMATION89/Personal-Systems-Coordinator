#!/usr/bin/env bash
# Run a command and run it once more only if it failed on a transient download error.
# Compile errors, test failures and checksum mismatches fail on the first attempt.
#
# Usage: ci/retry_downloads.sh command [argument...]
# PSC_RETRY_DELAY_SECONDS sets the pause before the second attempt.
set -uo pipefail

# Gradle: the repository answered "busy" or "server error".
server_busy='Received status code (429|500|502|503|504) from server'
# Gradle: a request failed, and the reason was the connection rather than the content.
request_failed="Could not (GET|HEAD) 'https://"
connection_lost='Read timed out|Connect timed out|Connection reset|Remote host terminated the handshake'

log="$(mktemp)"

"$@" 2>&1 | tee "$log"
status=${PIPESTATUS[0]}
[[ "$status" == 0 ]] && exit 0

if grep -Eq "$server_busy" "$log" ||
  { grep -Eq "$request_failed" "$log" && grep -Eq "$connection_lost" "$log"; }; then
  echo "::warning::A download failed; running the command once more." >&2
  sleep "${PSC_RETRY_DELAY_SECONDS:-60}"
  "$@"
  exit
fi
exit "$status"
