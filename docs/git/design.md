# Design

git-tools was built to keep the overhead of reviewing and updating repositories low.

I wanted to review local changes and unpushed commits in one place, then use the same commands
when working with nested repositories or a set of projects.

The app runs locally. Mimux's server hosts gtl's server role as its git module, which keeps the
project catalogue, settings and diff history so the CLI, terminal UI and mimux-gui's git window use the same data.

## Runtime overview

`gtl-cli` is the frontend process root: it translates terminal input into client requests and presents results; mimux-gui's git window does the same over mimux-server's authenticated listener.
`gtl-server` is the git module mimux-server hosts: it wires concrete adapters, serves requests, and executes application operations.
The CLI reaches it through private local gRPC on mimux-server's local socket.

```mermaid
flowchart TB
    subgraph frontends["Frontend process roots"]
        cli["gtl-cli<br/>Terminal commands"]
        window["mimux-gui<br/>Git window"]
    end
    client["gtl-client<br/>Client adapters"]
    server["gtl-server<br/>Git module in mimux-server"]
    application["gtl-application<br/>Use cases and ports"]
    infra["gtl-infra<br/>Concrete adapters and offline HTML"]

    cli --> client
    window -->|"Authenticated gRPC"| client
    client -->|"Native gRPC"| server
    server -->|"Executes"| application
    application -->|"Calls injected adapters"| infra
```

## Crate dependencies

`A → B` means crate A directly depends on crate B in Cargo.
This graph shows normal dependencies between the overview crates; dependencies on other workspace crates and external libraries are omitted.
Runtime calls above do not imply Cargo dependencies.

```mermaid
flowchart TB
    subgraph roots["Process roots"]
        cli["gtl-cli<br/>Frontend"]
        server["gtl-server<br/>Git module"]
    end
    client["gtl-client"]
    infra["gtl-infra"]
    application["gtl-application<br/>Use cases and ports"]
    wire["gtl-wire<br/>Shared contracts"]
    models["gtl-models<br/>Domain values"]

    cli --> client
    cli --> wire
    cli --> models
    server --> application
    server --> infra
    server --> wire
    server --> models
    client --> wire
    client --> models
    infra --> application
    infra --> models
    application --> wire
    application --> models
    wire --> models
```

## Crate roles

| Crate | Responsibility |
| --- | --- |
| `gtl-cli` | Frontend process root: parse CLI intent, prompt, format output, and choose exit status |
| `gtl-server` | The git module mimux-server hosts: adapter composition, application execution, services, and the diff window launch |
| `gtl-infra` | Concrete Git, persistence, filesystem, clock, and OS adapters, and static HTML artifacts |
| `gtl-models` | Domain values and typed failures |
| `gtl-wire` | Shared operation contracts and optional protobuf and gRPC codecs |
| `gtl-client` | Native gRPC clients; typed failure decoding |
| `gtl-application` | Git use cases, viewer sessions, cache, diff projection, and capability ports |
