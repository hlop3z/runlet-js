# Examples

The box ships **one built-in capability** (`http`). For anything else there are two
paths, and neither needs a broker or a second repo:

1. **`http` to a local service.** Run your service (any language) next to the box, allowlist it
   in `config.allowed_hosts` (e.g. `"localhost:8000"`), and call it with `$std.http`. The
   credentials live in your service; the request and the box never see them.
2. **Your own `CapabilityDef`.** Compile a driver plus its credentials into _your own_ binary via
   the `runlet-core` library. The capability's JS wrapper routes each op through
   `$std.io.call(name, action, payload)` to the in-process backend you bind with `with_backend`.

| Example                          | Language | Shows                                                               |
| -------------------------------- | -------- | ------------------------------------------------------------------- |
| [`kv-capability`](kv-capability) | Rust     | path 2: an in-process `CapabilityDef` compiled into your own binary |
| [`tauri-embed`](tauri-embed)     | Rust     | embedding the `LogicHost` in a desktop app (no HTTP server)         |

See also the fork-me capability guide: [`docs/03-capabilities.md`](../docs/03-capabilities.md).
