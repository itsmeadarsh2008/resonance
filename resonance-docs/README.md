# Resonance developer documentation

These guides describe the extension code that exists today and distinguish it
from the broader plugin architecture in [`references/SPEC.md`](../references/SPEC.md).

- [Self-hosting](self-hosting.md) — run the Solo profile, create an admin,
  configure network access, and back up the database.
- [Extensions overview](extensions.md) — current capabilities, status, and where
  to start.
- [Native metadata providers](native-metadata-provider.md) — add a compiled-in
  provider to the current server.
- [Plugin manifest reference](plugin-manifest.md) — TOML fields understood by
  the manifest parser.
- [Declarative metadata providers](declarative-provider.md) — the zero-code
  YAML mapper, how to register one at runtime, and its limitations.

> **Implementation status:** Native metadata providers and declarative YAML
> providers are wired into the server. The manifest parser and registry data
> structure exist, but Resonance does not discover or install third-party
> plugin packages at runtime. WASM and sidecar execution, a plugin CLI, and a
> registry are planned, not implemented.
