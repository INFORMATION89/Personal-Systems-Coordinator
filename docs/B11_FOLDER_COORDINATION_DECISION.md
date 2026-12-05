# B11 decision: folder initialization and sync from the command line

**Status:** decided 2026-12-05. The owner chose option A: close B11 as it stands. Prepared 2026-12-05.

## The question

B11 still lacks two commands: initialize a workspace folder, and sync a real folder. The architecture ([§5.2](ARCHITECTURE.md), host coordination) lets PSC write to a shared folder only when the host can stop every other program from writing to it during the operation. A command-line tool cannot promise that for an ordinary folder, such as one inside a cloud-sync client. The app hosts can (macOS in B19, Android in B20) because they control their own private directories.

The existing demo and the read-only `status`, `conflicts`, `connect` and `disconnect` commands are unaffected.

## Options

| Option | What it means | Pros | Cons |
|---|---|---|---|
| **A. Close B11 as is** | Keep the demo and inspection commands. Real folder sync is done by the app hosts. | No new risk. No change to the agreed design. | The CLI cannot sync a real folder by hand. |
| **B. Developer-only exclusive mode** | Add `init` and `sync` that run only when the person passes an explicit flag saying nothing else writes to the folders. PSC would also take an operating-system lock so two PSC commands cannot overlap. | Lets developers try real folders. | The flag is a promise, not enforcement, so it falls short of §5.2. A mistake can overwrite another program's save. Needs the architecture to allow a documented exception. |
| **C. Native macOS coordination** | Build the CLI's folder access on Apple's file coordination. | Real enforcement on macOS. | A Swift component in a Rust CLI, macOS only, and more to maintain. Out of scope for 1.0. |

## Recommendation

**Option A.** The product path (the Mac and Android hosts) is already covered and tested. Option B weakens a data-safety rule for a developer convenience. Revisit C only if folder sync from the command line becomes a product need.

## If the owner chooses B

Record the exception in `DECISIONS.md` and `ARCHITECTURE.md` first. Then a Sonnet or Codex session adds the two commands with the flag required, the lock, and tests for a refused run without the flag and for overlapping runs.
