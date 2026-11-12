# Crate boundaries

[The architecture gate](../xtask/src/verbs/check_structure.rs) owns crate roles and allowed dependency edges; consult it when adding crates or changing workspace dependencies.
[Architecture](../docs/agents/architecture.md) maps responsibilities to source owners.

- Keep domain invariants in models, serialization in wire, use cases and capability ports in application, and external adapters in infrastructure.
- Carry validated model values through application APIs; extract primitives at serialization or native-library boundaries.
- Keep server and browser framework types out of model and application APIs.
- Use [host_path](mimux-models/src/host_path.rs) for server-path text and cross-platform absolute-path checks; browser `std::path` uses Unix rules even when the server runs on Windows.
