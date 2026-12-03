# Standalone folder sync demo

From the repository root on macOS or Linux, run:

```sh
cargo run --locked -p psc-cli -- demo
```

The demo creates two fresh device folders and a third workspace folder. It sends a Markdown note from the first device to the second, brings a change back, and then verifies that both devices keep both versions after editing the same note independently. It reopens the first device's SQLite state to verify the conflict is still recorded. The process removes its temporary folders when it exits normally.

The demo supplies its own files and coordinates every writer inside the sample process. It takes no path arguments. Writing to ordinary shared folders requires host coordination that protects changes made by other writers.

## Inspect existing device state

Pass the path to a PSC device's existing SQLite database:

```sh
cargo run --locked -p psc-cli -- status /path/to/state.sqlite
cargo run --locked -p psc-cli -- conflicts /path/to/state.sqlite
```

`status` reports the bound route and the last recorded completed sync time as JSON. A missing value is reported as `null`. `conflicts` lists the original and copy paths and marks copies whose bytes are still staged as pending. Both commands read committed device state. They open the database read-only, skip migrations and use no sync lock. They report local records without contacting another device or reading synced content.

## Connect and disconnect

On macOS or Linux, select an initialized workspace. Place the SQLite database
in a device-local directory outside the workspace. Supply the app ID, its
workspace folder name, and a device UUID for a new database. Choose one of
the two connection commands for a given state database.

```sh
cargo run --locked -p psc-cli -- connect device.sqlite sample Sample "$DEVICE_UUID" folder /path/to/workspace
PSC_GITHUB_CLIENT_ID="$PSC_TEST_CLIENT_ID" \
  cargo run --locked -p psc-cli -- connect device.sqlite sample Sample "$DEVICE_UUID" github test-owner/psc-sync-test

# Inspect and disconnect the route you selected.
cargo run --locked -p psc-cli -- status device.sqlite
cargo run --locked -p psc-cli -- disconnect device.sqlite
```

GitHub connect verifies that the repository is private and writable. The branch
defaults to `main`. Supply a branch name after the repository to choose another.
For an empty test repository, append `--bootstrap <workspace-uuid>` and use a
new database path. This enables the adapter's guarded first commit. If the test
GitHub App client ID is absent, the CLI reads a test access token from standard
input. Credentials are held only for the duration of the command.

Folder connect reads workspace metadata without requiring permission to modify
the shared folder. Folder initialization and guarded sync are separate
operations. Disconnect retains the files, device ID, and conflict records and
clears the old route's checkpoint and comparison state. If recovery is pending,
finish it through the original route before disconnecting.
