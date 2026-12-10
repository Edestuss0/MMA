<div align="center">

# MMA Server Library

**A Rust server library with native C ABI and Go bindings.**

[English](README.md) · [Русский](README.ru.md)

</div>

MMA is a library for implementing server-side applications on the MMA server runtime. The core is written in Rust and uses Tokio for asynchronous networking. Applications can use the Rust API directly, integrate through the C ABI, or use the Go package built on top of that ABI.

This README documents the server library, its lifecycle, configuration, handlers, C ABI, and language bindings. It is not a client guide or a protocol specification.

## Contents

- [Capabilities](#capabilities)
- [Repository layout](#repository-layout)
- [Requirements](#requirements)
- [Build the Rust library](#build-the-rust-library)
- [Rust API](#rust-api)
  - [Minimal server](#minimal-rust-server)
  - [Router and handlers](#router-and-handlers)
  - [Channel handlers and server push](#channel-handlers-and-server-push)
  - [Server lifecycle](#server-lifecycle)
- [Configuration](#configuration)
  - [Rust defaults](#rust-default-configuration)
  - [Configuration fields](#configuration-fields)
  - [Dynamic configuration](#dynamic-configuration)
  - [TLS](#tls)
  - [Logging](#logging)
- [C ABI guide](#c-abi-guide)
  - [Build and link](#build-and-link-a-c-application)
  - [Server lifecycle](#c-server-lifecycle)
  - [C ABI structures](#c-abi-structures)
  - [Callbacks and memory ownership](#callbacks-and-memory-ownership)
  - [Response completion](#completing-a-route-request)
  - [ServerHandle](#c-serverhandle)
  - [Status codes](#c-abi-status-codes)
- [Go bindings](#go-bindings)
- [Limits and operational notes](#limits-and-operational-notes)
- [Tests and CI](#tests-and-ci)
- [Versioning](#versioning)

## Capabilities

- Asynchronous TCP server runtime built on Tokio.
- Application route registration through `Router`.
- Separate handlers for ordinary requests, channel messages, and channel lifecycle notifications.
- Per-connection state management and server-wide limits for active connections and in-flight work.
- Bounded outbound queues for channel connections.
- Server-initiated channel messages through `ServerHandle`.
- Optional server-side TLS using `tokio-rustls`.
- Runtime updates for the settings currently supported by `ServerHandle::change_config`.
- Rust API, C ABI, and Go bindings using `purego` (CGO is not required by the Go package).
- Native release artifacts for Windows x86-64, Linux x86-64, macOS x86-64, and macOS arm64.

The library provides the server runtime and integration surface. Authentication, authorization, application data validation, persistence, business logic, and application-level rate limiting belong to the application built on top of it.

## Repository layout

| Path | Purpose |
|---|---|
| `src/config/` | Server, TLS, logging, and framer configuration types |
| `src/core/server.rs` | Rust server construction, accepting connections, and shutdown |
| `src/core/router.rs` | Route and channel handler registration and dispatch |
| `src/core/handle.rs` | Runtime configuration updates and channel sending |
| `src/core/channel_hub.rs` | Registry of active channel connections and their outbound queues |
| `src/core/commands.rs` | Public request/response types and helper methods |
| `src/network/` | Per-connection state, request dispatch, and response writer |
| `src/protocol/framer.rs` | Internal frame encoder/decoder implementation |
| `src/c_api.rs` | Native C ABI implementation (ABI 4) |
| `include/mma.h` | Public C and C++ compatible header |
| `go/` | Go package `github.com/Edestuss0/MMA/go` (`package cabi`) |
| `examples/` | Rust and C server examples, with and without TLS |
| `tests/` | Rust tests |
| `.github/workflows/native-release.yml` | Rust/C/C++/Go CI and native artifact publishing |
| `CHANGELOG.md`, `CHANGELOG.ru.md` | Release history in English and Russian |
| `MMA_PROJECT_AUDIT_RU.md` | Technical audit of the repository snapshot used for this documentation update |

## Requirements

| Component | Requirement |
|---|---|
| Rust library | Stable Rust; edition 2024 |
| C consumer | C11-compatible compiler |
| C++ consumer | C++17-compatible compiler; the public header uses `extern "C"` guards |
| Go package | Go 1.25.5 or newer compatible with the module's `go` directive |
| Go native loader | `purego`; no CGO toolchain is required by the binding |

The Go native loader currently publishes/downloads binaries for `windows/amd64`, `linux/amd64`, `darwin/amd64`, and `darwin/arm64`. Other targets can use a locally built native library only if the platform ABI and callback support are compatible; the automatic release downloader does not publish those targets.

## Build the Rust library

From the repository root:

```bash
cargo fmt --all -- --check
cargo test --locked --all-targets
cargo build --locked --release --lib
cargo build --locked --release --examples
```

The library crate is configured as `rlib`, `cdylib`, and `staticlib`:

```toml
[lib]
crate-type = ["rlib", "cdylib", "staticlib"]
```

Typical release outputs include `libMMA.so` on Linux, `libMMA.dylib` on macOS, and `MMA.dll` plus the MSVC import library on Windows. The public C header is `include/mma.h`.

## Rust API

The Rust API is exposed through the public `config`, `core`, and `protocol` modules. A typical application creates a `Config`, constructs a `Server`, registers handlers in a `Router`, and runs the server.

### Minimal Rust server

For a local application using a path dependency:

```toml
[dependencies]
MMA = { path = "../MMA" }
bytes = "1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

A minimal route:

```rust
use std::error::Error;

use MMA::config::config::Config;
use MMA::core::router::Router;
use MMA::core::server::Server;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let config = Config {
        address: "127.0.0.1:8080".parse()?,
        ..Config::default()
    };

    let mut server = Server::new(config).await?;
    let mut router = Router::new();

    router.register_route("echo".to_owned(), |request, mut response| async move {
        response.payload = request.payload;
        response
    })?;

    server.run(router).await?;
    Ok(())
}
```

`Server::new` validates the configuration and binds the TCP listener. It can therefore return an error before `run` is called, for example when the address is unavailable. `run` then accepts connections and runs until Ctrl+C or server cancellation.

### Router and handlers

`Router::new()` creates an empty router. Register handlers before passing the router to `Server::run` or `Server::run_until`.

#### Ordinary route

```rust
router.register_route("calculate".to_owned(), |request, mut response| async move {
    let Some(input) = request.payload_str() else {
        response.set_status(MMA::core::commands::ResponseOpcode::BadRequest);
        response.payload = bytes::Bytes::from("Expected UTF-8 input");
        return response;
    };

    response.payload = bytes::Bytes::from(input.to_uppercase());
    response
})?;
```

The handler receives an owned `Request` and an initial `Response`. It returns a `Future<Output = Response>`. The closure and returned future must satisfy the `Send + Sync + 'static` bounds required by the router.

A missing route is answered with `NotFound`. A handler panic is contained by the request handling path and is converted to an internal-error response. The application should still validate all input and handle its own expected errors explicitly.

`Request` exposes:

- `headers` — request metadata;
- `route: Bytes` — the selected route name;
- `payload: Bytes` — request payload;
- `options: Vec<(Bytes, Bytes)>` — request options.

Convenience accessors include `payload_str`, `get_option_raw`, `get_option_str`, `get_option_bool`, and typed numeric getters (`i8`/`u8`, `i16`/`u16`, `i32`/`u32`, `i64`/`u64`, `i128`/`u128`, `f32`, and `f64`). Typed numeric accessors return `Option`; absent values or values that cannot be converted do not panic.

`Response::new(request_id, route)` creates a response with the default success status. The response can be modified through its public fields and helpers:

- `set_status(ResponseOpcode)`;
- `set_payload(Bytes)`;
- `set_route(Bytes)`;
- `set_option_raw`, `set_option_str`, `set_option_bool`;
- typed numeric setters for integer and floating-point values.

Setting an option with an existing key replaces its previous value; it does not append another value with the same key.

Route names must be non-empty and no longer than 255 UTF-8 bytes. Duplicate route names are rejected across ordinary routes and channel handlers. The reserved names `CHANNEL_CONNECT` and `CHANNEL_DISCONNECT` cannot be registered as application routes.

### Channel handlers and server push

Use `register_channel_handler` for application messages received on an established channel connection:

```rust
let handle = server.handle();

router.register_channel_handler("chat_send".to_owned(), {
    let handle = handle.clone();

    move |request, connection_id| {
        let handle = handle.clone();
        async move {
            let mut response = MMA::core::commands::Response::new(
                request.headers.req_id,
                bytes::Bytes::from_static(b"chat_send"),
            );
            response.payload = request.payload;

            // Example: send to the originating connection.
            let _ = handle.send_to_channel(connection_id, response).await;
        }
    }
})?;
```

The channel callback returns `()`: successful channel handling does not produce a normal route response. A missing channel route or a rejected request can still produce an error response.

Lifecycle hooks are registered separately:

```rust
router.register_on_channel_connect_handler(|request, connection_id| async move {
    tracing::info!(connection_id, "Channel connected");
});

router.register_on_channel_disconnect_handler(|request, connection_id| async move {
    tracing::info!(connection_id, "Channel disconnected");
});
```

The connect hook runs during channel setup. The disconnect hook is associated with the explicit channel-disconnect handling path; transport closure also removes the channel from the hub, but the current connection cleanup path does not consistently invoke the user disconnect hook for every transport failure. Applications that require a guaranteed lifecycle notification should account for this limitation.

`ServerHandle` provides two outbound methods:

```rust
handle.send_to_channel(connection_id, response).await?;
handle.try_send_to_channel(connection_id, response)?;
```

- A non-zero ID targets one active channel connection.
- ID `0` means broadcast to registered channel connections.
- `send_to_channel` awaits queue capacity. Broadcast is currently sequential, so a channel with a full queue can delay delivery to later channels.
- `try_send_to_channel` does not wait. A broadcast can be partially delivered; the method returns an error containing the accepted/total count when one or more queues reject the message.

Each channel connection currently has a bounded outbound queue with capacity 256. A full queue is backpressure, not durable storage; the library does not persist messages for disconnected clients.

### Server lifecycle

`Server` exposes:

| Method | Behavior |
|---|---|
| `Server::new(config).await` | Validate configuration and bind a TCP listener |
| `Server::from_listener(config, listener)` | Construct a server around an already-bound Tokio listener |
| `server.handle()` | Cloneable handle for configuration updates and channel sending |
| `server.local_addr()` | Return the listener's local socket address |
| `server.run(router).await` | Run until Ctrl+C or cancellation |
| `server.run_until(router, shutdown).await` | Run until the supplied future completes or the server is cancelled |
| `server.shutdown_token()` | Obtain a cancellation token |
| `server.shutdown_server()` | Cancel the server's stop token |

The listener is created before the server starts accepting connections. Register all routes before calling `run`/`run_until`. The `Router` is then shared by active connections.

## Configuration

The primary configuration type is `MMA::config::config::Config`. Start from `Config::default()` and override only the settings that the application needs. `Config::validate()` is also public.

### Rust default configuration

`Config::default()` currently uses:

| Setting | Default |
|---|---:|
| Address | `0.0.0.0:8080` |
| `max_batch` | `255` |
| `max_in_flight` | `1_024` |
| `max_connections` | `1_024` |
| `drain_timeout` | `2s` |
| `shutdown_grace` | `10s` |
| `request_timeout` | `10s` |
| `write_timeout` | `10s` |
| `socket_backoff` | `1ms` |
| TLS | Disabled |
| Logging | Enabled, `WARN`, target shown, ANSI disabled, lossy queue, capacity `32_768` |

**C ABI defaults are not identical to Rust defaults.** `mma_server_config_default()` currently supplies `max_batch = 16`, `max_in_flight = 1_024`, and `max_connections = 128_000`. The Go `DefaultServerConfig()` function reads these C ABI defaults. Do not assume the Rust and C/Go default limits are interchangeable.

### Configuration fields

| Field | Purpose and behavior |
|---|---|
| `address` | Local IP address and TCP port. Use an IP socket address; DNS resolution is not performed by the C ABI. |
| `frame_config` | Configuration passed to the internal request/response framing component. Use the default unless the deployed clients are configured consistently. This README does not describe the protocol's binary representation. |
| `max_batch` | Maximum number of queued responses the writer attempts to send before flushing a batch. Must be greater than zero. |
| `max_in_flight` | Server-wide semaphore limit for concurrently processed request work. Must be greater than zero. |
| `max_connections` | Maximum number of accepted active connections. Additional sockets are closed when no connection permit is available. Must be greater than zero. |
| `drain_timeout` | Maximum wait for the response writer to finish during connection cleanup. |
| `shutdown_grace` | Grace period for outstanding request tasks during server shutdown. |
| `request_timeout` | Maximum time allowed for request handling. |
| `write_timeout` | Timeout applied to writer batches/flush and writer close. |
| `socket_backoff` | Delay before retrying after an accept error. Must be non-zero and no greater than one second. |
| `tls_config` | `None` disables TLS; `Some(TlsConfig)` enables server-side TLS. |
| `logging_config` | Initial logging filter and non-blocking writer settings. See [Logging](#logging) for current limitations. |

Timeouts must be non-zero. `max_batch`, `max_in_flight`, `max_connections`, and the configured message-size limit must also be valid non-zero values. Configuration validation returns an error before the server is started when a value is invalid.

### Dynamic configuration

Obtain a handle and submit a complete new `Config`:

```rust
let handle = server.handle();
let mut next = current_config.clone();
next.request_timeout = std::time::Duration::from_secs(15);

handle.change_config(next)?;
```

`change_config` validates the new configuration and rejects changes to fields that require rebuilding server resources.

The current implementation allows runtime changes to:

- `frame_config`;
- `request_timeout`.

The following fields are immutable after server construction/start and are rejected when changed:

- `address`;
- `max_connections` and `max_in_flight`;
- `max_batch`;
- `write_timeout`;
- `socket_backoff`;
- `drain_timeout` and `shutdown_grace`;
- `tls_config`.

`logging_config` is not currently wired to a runtime logging watcher. Do not rely on changing it through `change_config` to reconfigure an already initialized logger. For the same reason, treat logging settings as startup settings in this release.

The listener, semaphores, TLS acceptor, and writer are created from startup configuration. This is why the corresponding settings cannot be changed through the handle.

A runtime change to the framing configuration is delivered to existing connections through Tokio `watch` and the per-connection framer state. Applications must coordinate any such change with their clients; `watch` distributes the latest configuration value and is not a protocol-level transition handshake.

### TLS

Rust configuration:

```rust
use std::time::Duration;
use MMA::config::config::{Config, TlsConfig};

let config = Config {
    tls_config: Some(TlsConfig {
        tls_certificate_path: "./certs/server.crt".to_owned(),
        tls_key_path: "./certs/server.key".to_owned(),
        tls_handshake_timeout: Duration::from_secs(10),
    }),
    ..Config::default()
};
```

The certificate and private key are read by the server process. The current TLS configuration uses server authentication only (`with_no_client_auth`): it does not request or validate client certificates. The handshake timeout must be non-zero. Certificate/key loading errors are reported during server construction.

### Logging

`LoggingConfig` currently contains:

| Field | Meaning |
|---|---|
| `enabled` | Enable or disable accepted events |
| `level` | `Error`, `Warn`, `Info`, `Debug`, or `Trace` |
| `show_target` | Include the event target/module |
| `ansi` | Enable ANSI formatting |
| `queue_capacity` | Non-blocking writer queue capacity; must be non-zero |
| `lossy` | Allow the writer queue to drop events rather than block producers when full |

The current `init_logging` implementation writes to stdout. It installs a process-global subscriber from `Server::run_until`, so it is not a per-connection facility and should only be initialized once in a process.

**Known implementation limitation:** the current `init_logging` function creates a `WorkerGuard` as a local variable and drops it before returning. The guard must be retained for the lifetime of the application for `tracing-appender`'s non-blocking worker to remain correctly managed. Runtime updates to `LoggingConfig` are also not connected to the server's `watch` channel. Fix these points before relying on non-blocking logging or runtime log-level changes in production.

## C ABI guide

The public native interface is defined by [`include/mma.h`](include/mma.h). The current runtime ABI version is **4**. Always check the library/header pair with `mma_abi_version()` and `MMA_ABI_VERSION`; do not combine a header and native library from different ABI versions.

### Build and link a C application

Build the shared library:

```bash
cargo build --locked --release --lib
```

Linux example:

```bash
cc -std=c11 -Wall -Wextra -Wpedantic -Werror \
  -I include examples/example_no_tls.c \
  -L target/release \
  -Wl,-rpath,"$PWD/target/release" \
  -lMMA -pthread \
  -o target/example_no_tls
```

The repository contains `examples/example_no_tls.c` and `examples/example_with_tls.c`. The CI workflow compiles both against ABI 4 and checks that `mma.h` is also accepted by a C++17 compiler.

### C server lifecycle

The normal lifecycle is:

1. Call `mma_abi_version()` and compare it with `MMA_ABI_VERSION`.
2. Initialize `MMA_ServerConfig` with `mma_server_config_default()`.
3. Change the required fields. Set `tls_config` to `NULL` when TLS is disabled.
4. Call `mma_server_create()`.
5. Register all route, channel, and lifecycle callbacks.
6. Call `mma_server_start()`.
7. After successful start, obtain `MMA_ServerHandle` with `mma_server_get_handle()` if the application needs server push or runtime configuration changes.
8. On shutdown, call `mma_server_stop()` from an application-owned thread, then `mma_server_destroy_checked()` (or `mma_server_destroy()` when the caller has ensured the context is valid).
9. Destroy each separately acquired `MMA_ServerHandle` with `mma_server_handle_destroy()` after no operation can still use it.

`mma_server_create()` creates the opaque server object; the C ABI server binds and starts its Tokio runtime during `mma_server_start()`. The C ABI owns the runtime thread. The C/C++ application does not need to create a Tokio runtime.

A compact lifecycle example:

```c
#include "mma.h"
#include <stdint.h>
#include <stdio.h>
#include <string.h>

static void echo_route(
    MMA_CompletionToken *token,
    const MMA_RequestInfo *request,
    void *user_data
) {
    (void)user_data;

    MMA_ResponseInfo response = {0};
    response.opcode = MMA_RESPONSE_OK;
    response.route = request->route;
    response.route_len = request->route_len;
    response.payload = request->payload;
    response.payload_len = request->payload_len;
    response.options = request->options;
    response.options_count = request->options_count;

    int32_t status = mma_request_complete(token, &response);
    if (status != MMA_OK) {
        fprintf(stderr, "mma_request_complete failed: %d\n", (int)status);
    }
}

int main(void) {
    MMA_ServerConfig config;
    MMA_Server *server = NULL;

    if (mma_abi_version() != MMA_ABI_VERSION) {
        return 1;
    }
    if (mma_server_config_default(&config) != MMA_OK) {
        return 1;
    }

    config.bind_ip = "127.0.0.1";
    config.port = 8080;

    if (mma_server_create(&config, &server) != MMA_OK) {
        return 1;
    }
    if (mma_server_register_route(
            server, (const uint8_t *)"echo", 4, echo_route, NULL) != MMA_OK) {
        mma_server_destroy(server);
        return 1;
    }
    if (mma_server_start(server) != MMA_OK) {
        mma_server_destroy(server);
        return 1;
    }

    /* Wait for the application's shutdown signal here. */

    int32_t stop_status = mma_server_stop(server);
    int32_t destroy_status = mma_server_destroy_checked(server);
    return stop_status == MMA_OK && destroy_status == MMA_OK ? 0 : 1;
}
```

The example deliberately returns from the callback only after calling `mma_request_complete`. A production application must also provide a real shutdown wait and handle all returned status codes.

### C ABI structures

The public header defines the following types:

| Type | Purpose |
|---|---|
| `MMA_Server` | Opaque server instance; allocate it only through `mma_server_create` |
| `MMA_ServerHandle` | Opaque handle for channel sending and permitted runtime updates |
| `MMA_CompletionToken` | Opaque callback-scoped route completion token |
| `MMA_ServerConfig` | Startup and runtime configuration passed by value through a pointer |
| `MMA_TLSConfig` | Certificate/key paths and handshake timeout |
| `MMA_LoggingConfig` | Initial logging settings |
| `MMA_FramerConfig` | Settings passed to the server's framing component; see the matching client configuration |
| `MMA_BigBytesConfig` | Nested numeric settings used by the framing component |
| `MMA_OptionInfo` | Borrowed key/value option descriptor |
| `MMA_RequestInfo` | Unified request descriptor for route, channel, and lifecycle callbacks |
| `MMA_ResponseInfo` | Borrowed response descriptor consumed during completion/send |

Important public fields:

| Structure | Fields | Meaning |
|---|---|---|
| `MMA_ServerConfig` | `bind_ip`, `port` | Local IP literal and TCP port; port `0` requests an OS-selected port. |
| `MMA_ServerConfig` | `tls_config` | Optional pointer to `MMA_TLSConfig`; `NULL` disables TLS. |
| `MMA_ServerConfig` | `drain_timeout_ms`, `shutdown_grace_ms`, `request_timeout_ms`, `write_timeout_ms` | Timeout values in milliseconds. |
| `MMA_ServerConfig` | `socket_backoff_us` | Accept-error retry delay in microseconds. |
| `MMA_ServerConfig` | `framer` | Settings passed to the internal framing component. |
| `MMA_ServerConfig` | `max_batch`, `max_in_flight`, `max_connections` | Writer batch and server-wide concurrency/connection limits. |
| `MMA_ServerConfig` | `logging_config` | Initial logging configuration. |
| `MMA_TLSConfig` | `tls_certificate_path`, `tls_key_path`, `tls_handshake_timeout` | PEM certificate path, private-key path and handshake timeout in milliseconds. |
| `MMA_LoggingConfig` | `queue_capacity`, `enabled`, `level`, `show_target`, `ansi`, `lossy` | Non-blocking writer queue and initial logging filter/formatting settings. Boolean fields are represented as `uint8_t` values `0` or `1`. |
| `MMA_OptionInfo` | `key`, `value`, `key_len`, `value_len` | Borrowed byte views for one option. Lengths are `uint16_t`. |
| `MMA_RequestInfo` | `route`, `payload`, `options` | Borrowed pointers to request data and option descriptors. |
| `MMA_RequestInfo` | `payload_len`, `request_id`, `route_len`, `opcode`, `version`, `options_count` | Request metadata and lengths. |
| `MMA_ResponseInfo` | `route`, `payload`, `options`, `payload_len`, `opcode`, `route_len`, `options_count` | Response data and metadata passed to completion or channel sending. |

The callback typedefs are:

```c
typedef void (*MMA_RouteCallback)(
    MMA_CompletionToken *token,
    const MMA_RequestInfo *request,
    void *user_data
);

typedef void (*MMA_ChannelCallback)(
    const MMA_RequestInfo *request,
    uint32_t connection_id,
    void *user_data
);
```

`bind_ip` must contain an IP address literal; the native layer does not resolve DNS names. `mma_server_create()` copies configuration strings into native-owned configuration data, so their storage only needs to remain valid for the duration of that call. Callback `user_data` has a different lifetime: it remains application-owned and must stay valid until callbacks can no longer run.

All `MMA_ServerConfig` timeout fields ending in `_ms` are milliseconds. `socket_backoff_us` is in microseconds. `MMA_TLSConfig.tls_handshake_timeout` is in milliseconds. `port` is a `uint16_t`; port `0` asks the operating system to select a port, which can be read after startup with `mma_server_local_port()`.

The C ABI defaults differ from Rust `Config::default()`. The current values returned by `mma_server_config_default()` include:

| Field | C ABI default |
|---|---:|
| `bind_ip` / `port` | `0.0.0.0:8080` |
| `max_batch` | `16` |
| `max_in_flight` | `1_024` |
| `max_connections` | `128_000` |
| `drain_timeout_ms` | `2_000` |
| `shutdown_grace_ms` | `10_000` |
| `request_timeout_ms` | `10_000` |
| `write_timeout_ms` | `10_000` |
| `socket_backoff_us` | `1_000` |
| `logging_config.queue_capacity` | `32_768` |
| `logging_config.enabled` | `1` |
| `logging_config.level` | `2` (`WARN`) |
| `logging_config.show_target` | `1` |
| `logging_config.ansi` | `0` |
| `logging_config.lossy` | `1` |
| TLS | Disabled (`NULL`) |

Always call `mma_server_config_default()` and modify the returned structure rather than constructing it from zero unless every required field is intentionally populated. `mma_server_create()` validates pointers, IP address, TLS configuration, logging values, limits, and framer settings.

### Exported C functions

| Function | Purpose |
|---|---|
| `mma_abi_version()` | Return the native ABI version (`4`) |
| `mma_server_config_default(out)` | Fill the default server configuration |
| `mma_server_create(config, out)` | Allocate an opaque server object |
| `mma_server_register_route(...)` | Register a route callback before start |
| `mma_server_register_channel_handler(...)` | Register an application channel callback before start |
| `mma_server_register_on_channel_connect_handler(...)` | Register the channel-connect lifecycle callback |
| `mma_server_register_on_channel_disconnect_handler(...)` | Register the channel-disconnect lifecycle callback |
| `mma_server_start(server)` | Start the native runtime and listener |
| `mma_server_local_port(server, out)` | Read the bound TCP port |
| `mma_server_get_handle(server, out)` | Obtain a separately owned handle after successful start |
| `mma_request_complete(token, response)` | Complete the current route callback |
| `mma_server_handle_send_to_channel(...)` | Non-blocking channel send; ID `0` broadcasts |
| `mma_server_handle_change_config(...)` | Request a permitted runtime configuration update |
| `mma_server_handle_destroy(handle)` | Destroy a separately owned handle |
| `mma_server_stop(server)` | Request shutdown and join the runtime thread |
| `mma_server_destroy_checked(server)` | Stop and destroy with callback-context protection |
| `mma_server_destroy(server)` | Convenience destroy function; ignores the checked status |

### Callbacks and memory ownership

The C ABI callback contract is strict:

- Route callbacks receive `MMA_CompletionToken *`, `const MMA_RequestInfo *`, and `user_data`.
- Channel and lifecycle callbacks receive `const MMA_RequestInfo *`, a `connection_id`, and `user_data`.
- All callbacks execute synchronously on a Tokio runtime worker. Keep them short and non-blocking. Blocking C code occupies a runtime worker; the request timeout cannot forcibly interrupt a blocked foreign callback.
- Request pointers, option descriptors, route/payload buffers, and the completion token are borrowed. They are valid only until the current callback returns.
- Do not save request pointers or pass them to another thread. Copy the data you need before returning.
- `user_data` is not owned or freed by MMA. Keep it valid and synchronize concurrent access for the entire period in which callbacks can run.
- Do not throw C++ exceptions or unwind across the callback boundary.
- Route callbacks must call `mma_request_complete()` exactly once before returning. Calling it from another thread or outside the active callback returns `MMA_CALLBACK_CONTEXT`.
- Channel and lifecycle callbacks are notifications; they do not complete a route response.

`MMA_ResponseInfo` is a borrowed descriptor. The library consumes its route, payload, and option data during `mma_request_complete()` or the channel-send call; the caller may use stack-owned descriptors as long as the pointed-to data remains valid until that function returns.

Calls that access the same `MMA_Server` object (create/register/start/local_port/get_handle/stop/destroy) must be externally serialized. Do not stop or destroy the server from one of its callbacks. A callback may request cancellation, but an application-owned thread must later call stop/destroy to join the runtime.

`MMA_ServerHandle` operations may be called concurrently while the handle remains alive. Its destruction must not race with send or configuration-update operations.

### Completing a route request

A route callback must construct a stack-owned `MMA_ResponseInfo`, then call:

```c
int32_t status = mma_request_complete(token, &response);
```

The response's request ID is taken from the active completion token; it is not a field in `MMA_ResponseInfo`. The server sets the response version. Set the desired status in `response.opcode`; set `route`, `route_len`, `payload`, `payload_len`, `options`, and `options_count` as needed.

The request and token cannot be retained for asynchronous completion. If the application needs long-running work, copy the required request data and schedule it in an application-owned executor; the C route callback still needs to complete synchronously before it returns.

### C ServerHandle

Obtain the handle after `mma_server_start()` succeeds:

```c
MMA_ServerHandle *handle = NULL;
if (mma_server_get_handle(server, &handle) != MMA_OK) {
    /* handle acquisition failed */
}
```

Channel send:

```c
MMA_ResponseInfo message = {0};
message.opcode = MMA_RESPONSE_CHANNEL_MESSAGE;
message.route = (const uint8_t *)"notification";
message.route_len = (uint8_t)strlen("notification");
message.payload = payload;
message.payload_len = (uint32_t)payload_len;

int32_t status = mma_server_handle_send_to_channel(
    handle, connection_id, request_id, &message
);
```

The native C API uses a non-blocking channel send. A full outbound queue, unknown connection ID, or partially failed broadcast is reported as `MMA_SERVER_ERROR`. ID `0` broadcasts to registered channels.

For runtime configuration, build a full `MMA_ServerConfig` that preserves all immutable startup values and call `mma_server_handle_change_config()`. The current server accepts changes to the framing configuration and request timeout; startup-bound resources and limits cannot be changed through this API.

### C ABI status codes

| Code | Constant | Meaning |
|---:|---|---|
| `0` | `MMA_OK` | Success |
| `-1` | `MMA_INVALID_ARGUMENT` | Invalid pointer or argument |
| `-2` | `MMA_INVALID_CONFIG` | Configuration rejected |
| `-3` | `MMA_SERVER_ERROR` | Server operation failed |
| `-4` | `MMA_SERVER_ALREADY_STARTED` | Operation is not valid after start or server already started |
| `-5` | `MMA_REQUEST_ALREADY_COMPLETED` | The active request was already completed |
| `-6` | `MMA_REQUEST_CANCELLED` | Request was cancelled or timed out |
| `-7` | `MMA_CALLBACK_CONTEXT` | Operation requires an external/non-callback context |

The exact callback and ownership rules in `include/mma.h` are normative. Read that header alongside this guide when integrating from C or C++.

## Go bindings

The Go package is in [`go/`](go/). Its import path is `github.com/Edestuss0/MMA/go`; the package name is `cabi`. The Go guide is available in [English](go/README.md) and [Russian](go/README.ru.md).

The binding uses `purego` to load the Rust native library dynamically. It checks that the loaded library reports ABI 4 before resolving the remaining symbols. It does not require CGO.

Start from `cabi.DefaultServerConfig()` rather than a zero-value `ServerConfig`. The default helper queries the native C ABI and therefore loads the native library.

## Limits and operational notes

- `max_connections` and `max_in_flight` are startup-created semaphores; the current implementation does not resize them at runtime.
- `max_batch` and `write_timeout` are captured when the per-connection writer is created; they are not runtime-updatable.
- `address` and TLS settings determine listener/acceptor construction and require a restart to change.
- The channel outbound queue is bounded. `send_to_channel` can wait for capacity; `try_send_to_channel` can reject a send. Broadcast with the async method is sequential and can be delayed by a slow receiver.
- The current user disconnect hook is associated with an explicit channel-disconnect request; transport EOF/connection cleanup removes the channel but does not guarantee the user hook is called in every path.
- Synchronous Rust/C/Go handlers should not perform blocking I/O or long CPU work on Tokio workers. Use application-owned bounded executors for blocking work.
- The current C callback model is synchronous and callback-scoped. It does not support retaining the completion token for later completion.
- TLS currently verifies the server side only; no client certificate authentication is configured by the Rust TLS builder.
- Logging has the implementation limitations listed in [Logging](#logging). Do not treat runtime log reconfiguration or guaranteed non-blocking flush as supported until those issues are fixed.

## Tests and CI

The repository workflow currently runs:

```bash
cargo fmt --all -- --check
cargo test --locked --all-targets
cargo build --locked --release --lib
cargo build --locked --release --examples
go test ./go
go vet ./go
```

It also compiles both C examples against the native library, checks C++17 header compatibility, runs Go native integration tests on Linux and Windows, and packages native releases for four operating-system/architecture targets.

To run the Go native integration tests against a local release build:

```bash
cargo build --locked --release --lib
MMA_NATIVE_DIR="$PWD/target/release" go test -tags native_integration ./go
```

On Windows PowerShell:

```powershell
cargo build --locked --release --lib
$env:MMA_NATIVE_DIR = (Resolve-Path .\target\release).Path
go test -tags native_integration ./go
```

## Versioning

The repository tracks several independent versions:

| Version | Current value | Meaning |
|---|---:|---|
| Rust package | `0.3.0` | Cargo package version |
| Native C ABI | `4` | `MMA_ABI_VERSION` / `mma_abi_version()` |
| Go module | `github.com/Edestuss0/MMA` | Go module containing the `go` subpackage |

The C ABI version is not the Cargo package version. A native library and its C/Go bindings must agree on ABI version. The Go loader rejects a native library whose `mma_abi_version()` does not equal the version required by the binding.

For release history, see [CHANGELOG.md](CHANGELOG.md) and [CHANGELOG.ru.md](CHANGELOG.ru.md).
