# Standalone folder sync demo

From the repository root on macOS or Linux, run:

```sh
cargo run --locked -p psc-cli -- demo
```

The demo creates two fresh device folders and a third workspace folder. It sends a Markdown note from the first device to the second, brings a change back, and then verifies that both devices keep both versions after editing the same note independently. It reopens the first device's SQLite state to verify the conflict is still recorded. The process removes its temporary folders when it exits normally.

The demo supplies its own files and coordinates every writer inside the sample process. It takes no path arguments. Operating on chosen folders requires host coordination that protects changes made by other writers.

## Inspect existing device state

Pass the path to a PSC device's existing SQLite database:

```sh
cargo run --locked -p psc-cli -- status /path/to/state.sqlite
cargo run --locked -p psc-cli -- conflicts /path/to/state.sqlite
```

`status` reports the bound route and the last recorded completed sync time as JSON. A missing value is reported as `null`. `conflicts` lists the original and copy paths and marks copies whose bytes are still staged as pending. Both commands read committed device state. They open the database read-only, skip migrations and use no sync lock. They report local records without contacting another device or reading synced content.
