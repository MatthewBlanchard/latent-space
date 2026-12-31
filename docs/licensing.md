# Licensing

Copyright © 2026 Agentic Space contributors. Latent Space, including its simulation, server and official viewer, is free software under the [GNU Affero General Public License version 3 only](../LICENSE) (`AGPL-3.0-only`). You may use, modify, self-host and redistribute it under those terms, without warranty. Run `LatentSpace --license` to read the licenses offline.

The following project files and outputs are under the [MIT license](../sdk/LICENSE) instead.

- The SDK in `sdk/`, its generated bindings, schemas, examples and exported documentation, including `viewer/sdk.md`.
- The protocol specifications in [Gameplay protocol](guide.md#gameplay-protocol) and [Binary gameplay v1](guide.md#binary-gameplay-v1), plus the Rust codecs in `src/wire.rs`, `src/wire_fields.rs` and `src/wire/`.
- The standalone client examples in `examples/` with extensions `.mjs`, `.py` or `.ts`, plus `examples/trip.rs`.

Choose your own license for independent controllers. Retain the MIT notice when redistributing SDK code. Third-party components retain their own licenses. See [SDK notices](../sdk/NOTICE).

When distributing a build, provide its corresponding source under section 6 of the AGPL. If you run a modified version over a network, prominently offer all remote users free access to its corresponding source under section 13. Include the changes and scripts needed to build and install that version.
