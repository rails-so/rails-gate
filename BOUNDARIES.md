# Boundaries

- `crates/rails-gate/` is the standalone MIT policy-hook binary. The workspace has no service or runtime dependencies.
- Keep managed auth, billing, workers, protocol schemas, and chat UI out of the binary. MIT chat schemas, generated types, conformance, Kit v2 schemas, and Swift generation belong in `rails`.
- The FSL Workspace owns chat UI, streaming, the direct T3 adapter, the MCP Apps host, and server-side `kit-dsl` composition. `rails-ios` consumes generated contracts. `rails-inbox` owns `NeedItem`, settling, and receipts across clients.
