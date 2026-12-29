#!/bin/sh
# Runs a script with the Python this computer has: "python3" on a Mac, often only "python" on Windows.
# Without one it does nothing, and CI does the check.
for p in python3 python; do
  "$p" -c "import sys; sys.exit(sys.version_info < (3, 8))" 2>/dev/null && exec "$p" "$@"
done
exit 0
