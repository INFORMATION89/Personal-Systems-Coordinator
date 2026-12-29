# Plan

PSC is shared sync code that the owner's apps plug into. The steps are in the [implementation plan](IMPLEMENTATION_PLAN.md), and the design is in [architecture](ARCHITECTURE.md).

## Must stay true

Going against one of these is always the owner's decision. Each one comes from the [principles](PRINCIPLES.md) or the [decision register](DECISIONS.md).

- **No server of its own.** PSC never runs a backend, relay, storage or accounts.
- **The person chooses the storage,** and a plain local folder is always an option.
- **Apps work without a network,** and keep their own copy of their data.
- **Files stay readable** without PSC.
- **A conflict never loses data.** Both versions stay.
- **For one person's own devices.** Sharing between people is not part of it.
- **No interface.** Apps draw their own screens.
