# Crate boundaries

Check the [crate roles and dependency rules](../xtask/src/verbs/check_structure.rs) before adding crates or changing workspace dependencies.
[Architecture](../docs/agents/architecture.md) lists the source files for each responsibility.

- Keep domain invariants in models, serialization in wire, use cases and capability ports in application, and external adapters in infrastructure.
- Carry validated model values through application APIs; extract primitives at serialization or native-library boundaries.
- Keep server and browser framework types out of model and application APIs.
- Use [host_path](mimux-models/src/host_path.rs) to represent server paths and check whether they're absolute. In the browser, `std::path` uses Unix rules even when the server runs on Windows.
