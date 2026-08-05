# Backend work

Read [Project architecture](architecture.md) before changing backend ownership or dependencies.

## Server boundary

The server is the process shell. Keep HTTP and WebSocket translation, status and protocol mapping, CLI parsing, dependency composition, and process lifetime there. Put feature decisions in application operations and concrete external I/O in infrastructure adapters.

Endpoint adapters may validate transport shape and translate application values to wire responses. They call exactly one application operation. Endpoint-local filtering, ordering, access policy, or feature validation belongs in the owning application slice.

Keep application operations local to their feature. Add a shared helper or port only when a second production caller, a genuine external boundary, or substantial named complexity earns it.

## Stream and process lifecycles

- Give each terminal bridge one cancellation owner and converge every exit path on its teardown.
- Join spawned work. Abort-on-drop is a safety net, not the normal lifecycle.
- Bound queues, admission, waits, and shutdown. Treat saturation as a visible stop or refusal instead of buffering without limit.
- Keep blocking reads, process shutdown, and thread joins off asynchronous workers.
- Keep protocol frames, capacities, heartbeat policy, and shutdown timings in source-owned types and tests rather than duplicating their values in agent documentation.

## Backend tests

Test pure decisions beside their application operations. Test adapters and process behavior through their real boundaries.

Server surface tests spawn the built `mimux-server` binary on an ephemeral port. Isolate application state in a temporary directory, provide external executable fixtures through the child process environment, and guard every child with kill-on-drop cleanup. Do not replace endpoint dependencies with in-process mocks when the process boundary is the behavior under test.

Follow [Verification](verification.md) for focused feedback, runtime driving, and the binding gate.
