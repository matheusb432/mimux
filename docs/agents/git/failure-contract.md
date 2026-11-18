# Failure contract

Read this when adding a failure reason, changing status mapping, or changing how a caller presents errors.
`gtl_models::failure::Failure` is the caller-facing vocabulary; each reason has a fixed `ErrorClass` and English `Display` text.
Clients branch on typed reasons, never on text.

Application errors derive `ErrorMeta` to expose a public reason, transparently classify an inner error, or keep a private cause in server logs.
`gtl_models::failure::ErrorMeta` re-exports the derive from `vendor/error-meta`; failure types and traits stay in `gtl-models`.
Verbatim Git and parser output belongs in `ExternalDiagnostic`, separate from the user message.

`crates/gtl-server/src/services/status.rs` centralizes error status construction.
It maps classes to gRPC codes and carries the typed failure in `google.rpc.Status` details.
In-band refusals carry the same failure message.
`gtl-client` decodes these into `ViewerClientError`; the CLI chooses its exit status from the class, and the viewer localizes the reason at render time.

Adding, removing, or changing a reason or an in-band failure field changes the viewer contract.
Reserve removed protobuf fields and bump `VIEWER_PROTOCOL_VERSION`.
Verify model classification, wire round trips, server mapping, and caller presentation at their owning boundaries.
