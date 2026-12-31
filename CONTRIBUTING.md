# Contributing to Latent Space

Bug reports are welcome. Include the revision, what you tried and what happened. Remove session files, credentials and private save data before sharing logs.

## Testing

To test a change, run `cargo test --locked --all-features` in a development shell without Steam release variables.

With the Linux client built, Node 24 and Python 3 can run `node tests/desktop.mjs` to check SDK export, a complete trip and restart recovery.

The [design notes](docs/design.md) cover proposed mechanics and performance targets. See the [benchmark history](docs/benchmarks.md) for workloads and the [Steam build notes](docs/steam.md) for distribution details.
