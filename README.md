<div align="center">

# MMA Network Protocol

**A configurable binary TCP protocol with a Rust server, C ABI and Go bindings.**

[English](README.md) · [Русский](README.ru.md)

</div>

MMA is a binary TCP protocol with two connection modes: request/response (`Once`) and persistent channel connections (`Channel`). Its framing layout is configurable: both peers must use the same `FramerConfig`, but the positions of header fields and the order of body sections can be changed for a deployment.

## Contents

- [Features](#features)
- [Repository layout](#repository-layout)
- [Wire protocol](#wire-protocol)
- [Connection model](#connection-model)
- [Configuration](#configuration)
- [Rust API](#rust-api)
- [C ABI 3](#c-abi-3)
- [Go API](#go-api)
- [Channel delivery semantics](#channel-delivery-semantics)
- [Security and operational limits](#security-and-operational-limits)

## Features

- TCP request/response and persistent channel connections.
- Configurable header field positions, body section ordering and option key/value ordering.
- Async Rust server built on Tokio.
- Optional server-side TLS using `tokio-rustls`.
- Global in-flight request and connection limits.
- Per-channel bounded message queues and server push through `ServerHandle`.
- Runtime updates for the framing profile and request timeout.
- C ABI 3 with one callback-scoped `MMA_RequestInfo` descriptor and one response descriptor.
- Go bindings using `purego`, callback-scoped zero-copy request views and a reusable `ResponseBuilder`.
- Native release packages for Windows x86-64, Linux x86-64, macOS x86-64 and macOS arm64.

MMA does not define authentication, client discovery, durable message delivery or a client implementation. The configurable layout is not encryption and must not be treated as a security boundary.

## Repository layout

| Path | Purpose |
|---|---|
| `src/config/` | Server, TLS and framing configuration |
| `src/core/` | Request/response types, routing, server, channel hub and handle |
| `src/network/` | Per-connection state, request handling, writer and shutdown |
| `src/protocol/framer.rs` | Frame encoder and decoder |
| `src/c_api.rs` | Native ABI 3 implementation |
| `include/mma.h` | Public C ABI 3 header |
| `go/` | Go package `github.com/Edestuss0/MMA/go` |
| `examples/` | Rust and C server examples |
| `tests/protocol/` | Framer encode/decode tests |
| `.github/workflows/native-release.yml` | Tests and multi-platform native release workflow |
| `README.ru.md` | Russian documentation |
| `CHANGELOG.md` | English release history |
| `CHANGELOG.ru.md` | Russian release history |

## Wire protocol

### Logical frame

A request has the logical fields:

`opcode`, `version`, `req_id`, `route`, `options`, `payload`.

A response contains `opcode`, `version`, `req_id`, `options` and `payload`; it has no route section.

The header has `header_length` bytes. Four one-byte fields are placed at configured positions. The final 12 bytes contain three 4-byte big-endian values: `options_len`, `payload_len` and `req_id`, in an order selected by `big_bytes_config`. The body contains route, options and payload in the configured order.

`*_pos` fields are 1-based. `header_length` must be at least 17 bytes. The default `FramerConfig` uses a 17-byte header; the sample Rust server in `examples/example_no_tls.rs` uses a custom 29-byte profile.

### FramerConfig

| Field | Meaning |
|---|---|
| `max_message_length` | Maximum combined body size (route + options + payload), in bytes |
| `opcode_pos`, `version_pos`, `route_len_pos`, `options_count_pos` | 1-based header positions of one-byte fields; all must be distinct and fit before the 12-byte suffix |
| `header_length` | Header size, from 17 to 255 bytes |
| `route_order`, `options_order`, `payload_order` | A permutation of `1`, `2`, `3` defining body section order |
| `big_bytes_config.options_len_order` | Slot number of `options_len` in the final 12 bytes |
| `big_bytes_config.payload_len_order` | Slot number of `payload_len` |
| `big_bytes_config.req_id_order` | Slot number of `req_id` |
| `options_key_first` | `true`: key then value; `false`: value then key |

Both peers must use exactly the same wire profile. A mismatch is not negotiated: the server will parse the bytes using its own configuration and will normally reject the malformed frame.

### Opcodes

Request opcodes:

| Value | Name | Meaning |
|---:|---|---|
| 1 | `ChannelConnect` | Start channel mode; route must be `CHANNEL_CONNECT` |
| 2 | `Once` | Request/response operation |
| 3 | `ChannelMessage` | Channel message or explicit disconnect |

Response opcodes:

| Value | Name |
|---:|---|
| 1 | `Ok` | Successful response |
| 2 | `BadRequest` | Invalid request |
| 3 | `Unauthorized` | Application authentication failure |
| 4 | `Forbidden` | Application authorization failure |
| 5 | `NotFound` | Unknown route |
| 6 | `Conflict` | Connection state conflict |
| 7 | `InternalError` | Handler/server error |
| 8 | `ChannelMessage` | Server-to-client channel message |
| 9 | `Shutdown` | Server shutdown notification |
| 10 | `ChannelConnected` | Channel connection accepted |
| 11 | `Timeout` | Request handler timeout |

`MMA_VERSION` is currently `1`. It is independent of the C ABI version.

### Options

Each option is encoded as two 16-bit big-endian lengths followed by its key and value. Key and value are 1–65,535 bytes; a frame can contain 0–255 options. Empty key/value entries are rejected. Duplicate option keys are accepted on the wire and retain their order; application code must enforce uniqueness if required.

Rust `Request` and `Response` provide raw, string, boolean and numeric option helpers. Numeric values use big-endian representation. The supported numeric helpers cover signed/unsigned 8-, 16-, 32-, 64- and 128-bit integers, plus `f32` and `f64`.

## Connection model

A TCP connection begins in `Fresh` state and transitions to exactly one interaction mode:

```text
Fresh -- Once ----------> Once
Fresh -- ChannelConnect -> Channel
```

- In `Once`, multiple `Once` requests are accepted. Responses may complete out of order; clients must correlate them by `req_id`.
- In `Channel`, the client sends `ChannelMessage` frames and the server may push messages through the channel queue.
- A `ChannelConnect` request must use the reserved route `CHANNEL_CONNECT` (case-insensitive). Otherwise the server returns `BadRequest` and the connection remains fresh.
- A `ChannelMessage` with route `CHANNEL_DISCONNECT` runs the user disconnect hook, unregisters the channel and closes the connection without a normal response.
- Sending a request type incompatible with the established connection mode returns a state-mismatch response.

The connection context serializes state transitions. Request handlers run as in-flight Tokio tasks, bounded by the server-wide `max_in_flight` semaphore.

The user disconnect hook is not a reliable transport-close notification: a peer that disappears abruptly (EOF/reset) has its channel unregistered, but the user hook is not called for that abnormal close. Release per-connection application state accordingly; do not rely on the hook alone.

## Configuration

### Rust defaults

`Config::default()` currently sets:

| Setting | Rust default |
|---|---:|
| Bind address | `0.0.0.0:8080` |
| `max_batch` | 255 |
| `max_in_flight` | 1,024 |
| `max_connections` | 1,024 |
| `max_message_length` | 10,000,000 bytes |
| `drain_timeout` | 2 s |
| `shutdown_grace` | 10 s |
| `request_timeout` | 10 s |
| `write_timeout` | 10 s |
| `socket_backoff` | 1 ms (maximum accepted value: 1 s) |
| TLS | disabled |

`Config::validate()` rejects zero connection/request/batch limits, port 0, invalid framing configuration, zero drain/shutdown/request/write timeouts and socket backoff above one second.

### C and Go defaults

Native C defaults are not identical to `Config::default()`:

| Setting | `mma_server_config_default()` |
|---|---:|
| Bind address | `0.0.0.0:8080` |
| `max_batch` | 16 |
| `max_in_flight` | 1,024 |
| `max_connections` | 128,000 |
| `drain_timeout_ms` | 2,000 |
| `shutdown_grace_ms` | 10,000 |
| `request_timeout_ms` | 10,000 |
| `write_timeout_ms` | 10,000 |
| `socket_backoff_us` | 1,000 |
| TLS | disabled |

`DefaultServerConfig()` in Go obtains these native defaults. Therefore Go callers get the C defaults, not the Rust `Config::default()` values.

All C timeout fields ending in `_ms` are milliseconds; `socket_backoff_us` is microseconds. Go uses `time.Duration`.

### Dynamic configuration

`ServerHandle::change_config`, `mma_server_handle_change_config` and Go `ServerHandle.ChangeConfig` allow updating the framing profile and `request_timeout` while the server is running. Binding address, connection and in-flight limits, batch size, drain/shutdown/write timeouts, socket backoff and TLS settings require a server restart and are rejected by the current implementation.

TLS is configured before server construction. Do not start a plaintext server and expect a later `ChangeConfig` call to turn TLS on.

## Rust API

Minimal server:

```rust
use bytes::Bytes;
use MMA::config::config::Config;
use MMA::core::{
    commands::{Request, Response},
    router::Router,
    server::Server,
};

async fn echo(request: Request, mut response: Response) -> Response {
    response.payload = Bytes::clone(&request.payload);
    response
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let mut server = Server::new(Config::default()).await?;
    let mut router = Router::new();
    router.register_route("ECHO".to_owned(), echo).expect("valid route");
    server.run(router).await
}
```

Use `ServerHandle` for channel sends and configuration changes:

- `send_to_channel(id, response).await` waits for queue capacity.
- `try_send_to_channel(id, response)` does not wait and can return an error when a target queue is full.
- `id == 0` broadcasts to all currently connected channels.

See `examples/example_no_tls.rs` for the complete route/channel example. For TLS, construct `Config` with `tls_config: Some(TlsConfig { ... })` before calling `Server::new`.

## C ABI 3

The public declarations are in [`include/mma.h`](include/mma.h). The runtime ABI version is returned by `mma_abi_version()` and is currently `3`; the header also defines `MMA_ABI_VERSION` as `3`.

### One request descriptor

```c
typedef struct MMA_OptionInfo {
    const uint8_t *key;
    size_t key_len;
    const uint8_t *value;
    size_t value_len;
} MMA_OptionInfo;

typedef struct MMA_RequestInfo {
    const uint8_t *route;
    size_t route_len;
    uint8_t opcode;
    uint8_t version;
    uint32_t request_id;
    const uint8_t *payload;
    size_t payload_len;
    const MMA_OptionInfo *options;
    size_t options_count;
} MMA_RequestInfo;
```

Route callback:

```c
typedef void (*MMA_RouteCallback)(
    MMA_CompletionToken *token,
    const MMA_RequestInfo *request,
    void *user_data
);
```

Channel/lifecycle callback:

```c
typedef void (*MMA_ChannelCallback)(
    const MMA_RequestInfo *request,
    uint32_t connection_id,
    void *user_data
);
```

A route callback completes its response exactly once before returning:

```c
MMA_ResponseInfo response = {
    .opcode = MMA_RESPONSE_OK,
    .payload = request->payload,
    .payload_len = request->payload_len,
    .options = NULL,
    .options_count = 0,
};
int32_t status = mma_request_complete(token, &response);
```

The example illustrates the descriptor contract; production code must check the return code and keep response memory valid through the call.

### Lifetime and execution rules

- `MMA_RequestInfo`, its route/payload pointers, the option array and the option key/value pointers are borrowed. They are valid only until the corresponding callback returns.
- `MMA_CompletionToken` is callback-scoped and thread-scoped. Use it only in the route callback that received it. Do not keep it, pass it to a goroutine or call it after callback return.
- `mma_request_complete()` copies response data before returning, except when payload pointer and length exactly match the original request payload; in that case the Rust implementation shares the original `Bytes` allocation.
- Route/channel/lifecycle callbacks execute synchronously on Tokio worker threads. Do not block or perform long CPU work inside them.
- Channel and lifecycle callbacks are notifications and do not produce route responses.
- Do not stop or destroy a server from one of its own callbacks. Stop/destroy from an external thread so the runtime can be joined.
- A server handle is obtained only after `mma_server_start()` returns `MMA_OK`. Its lifetime is independent; do not destroy it while another operation is using it.

ABI 3 removes the old retained-request API (`MMA_Request`, `mma_request_retain/release`, getters), opaque response construction (`MMA_Response`, `mma_response_new`, setters) and asynchronous route completion after callback return. C applications must be rebuilt against the matching ABI 3 header and library.

## Go API

The Go module is the repository root module:

```go
module github.com/Edestuss0/MMA

go 1.25.5
```

The package import path is:

```go
import cabi "github.com/Edestuss0/MMA/go"
```

Go 1.25.5 or newer is required by the current `go.mod`. The binding uses `github.com/ebitengine/purego` and requires the matching ABI 3 native library. It supports the native targets handled by the loader: Windows amd64, Linux amd64, macOS amd64 and macOS arm64.

### Minimal Go server

```go
package main

import (
    "log"

    cabi "github.com/Edestuss0/MMA/go"
)

func main() {
    config, err := cabi.DefaultServerConfig()
    if err != nil { log.Fatal(err) }

    server, err := cabi.NewServer(config)
    if err != nil { log.Fatal(err) }
    defer server.Close()

    if err := server.RegisterRoute("ECHO", func(
        request *cabi.RequestInfo,
        response *cabi.ResponseBuilder,
    ) error {
        // Same borrowed payload pointer: native completion can reuse Rust Bytes.
        return response.SetPayload(request.Payload)
    }); err != nil {
        log.Fatal(err)
    }

    if err := server.Start(); err != nil { log.Fatal(err) }

    port, err := server.BoundPort()
    if err != nil { log.Fatal(err) }
    log.Printf("MMA listening on :%d", port)

    // Keep the process alive here; call Stop/Close from the controlling goroutine.
    select {}
}
```

For TLS, use `NewServerWithTLS(config, cabi.TLSConfig{CertificatePath: ..., KeyPath: ..., HandshakeTimeout: ...})`.

### Go request and response model

- `RequestInfo` is the only public request representation. Its `Route`, `Payload` and `Options` are borrowed views during synchronous callbacks. Treat `Payload` as read-only.
- Call `request.Clone()` before retaining a request, mutating payload bytes or passing it to another goroutine. `Clone()` produces owned data.
- `RouteHandler` is synchronous: `func(*RequestInfo, *ResponseBuilder) error`. It must finish the response before returning.
- `ChannelHandler` is synchronous and returns an error for logging/diagnostics; it does not produce a route response.
- `RegisterAsyncChannelHandler` and async lifecycle registrations clone the request and dispatch each callback on a Go goroutine. They are not a bounded worker pool. For high-volume work, use a bounded application queue and an explicit overload policy.
- There is no asynchronous route handler in ABI 3. Deferring route completion would require a separate native deferred-completion contract; retaining a `RequestInfo` or `CompletionToken` is not safe.
- `ResponseBuilder.SetPayload(request.Payload)` can use the zero-copy ECHO path when pointer and length are unchanged. Short payloads can be stored in its inline buffer; other response payloads are copied by Rust during completion.
- `ResponseBuilder.SetPayloadString` avoids a Go string-to-byte conversion; the string must remain live until the synchronous native completion returns (the builder handles this).
- `ResponseBuilder.AddOption` stores native descriptors for option strings; the Go side keeps the source strings live through completion.

### Native library discovery

Set `MMA_NATIVE_DIR` to the directory containing the native library if it is not in the default search locations:

PowerShell:

```powershell
$env:MMA_NATIVE_DIR = "E:\projects\messanger\MMA\target\release"
go run .\cmd\server
```

The loader resolves `mma_abi_version` first and rejects anything other than ABI 3 before binding the remaining symbols. A library from release `v0.2.1` is ABI 2 and is not compatible with the current Go package. When `MMA_NATIVE_DIR` is unset, the loader selects a versioned GitHub Release asset from `MMA_NATIVE_VERSION` or Go build information, caches it and verifies its SHA-256 file. When build information is unavailable it falls back to `latest`; therefore local development builds must set `MMA_NATIVE_DIR` to the matching freshly built library. `MMA_NATIVE_REFRESH=1` forces a refresh of a cached `latest` asset.

See [`go/README.md`](go/README.md) for the complete Go API reference, configuration fields, lifecycle, errors and examples.

## Channel delivery semantics

Each channel connection has a bounded queue of 256 responses.

- Sending to a non-zero connection ID targets that channel only. Unknown IDs and closed/full queues return an error.
- Sending to ID `0` broadcasts to all currently registered channels.
- Rust `send_to_channel()` waits for each channel queue in sequence. A slow or non-reading client can therefore delay the broadcast to later clients.
- `try_send_to_channel()` and the C/Go non-blocking handle send do not wait. A broadcast may be partially accepted; the function reports an error, but messages already enqueued are not rolled back.
- The channel queue is not durable storage. There is no retry, replay or exactly-once delivery guarantee.

Channel IDs are non-zero and duplicate registrations are rejected.

## Security and operational limits

- TLS is optional and server-side only. There is no built-in client authentication, application authentication, authorization policy or replay protection.
- Use a trusted certificate chain and verify the server name on the client side. Do not commit private keys.
- The layout is obfuscation, not encryption. Without TLS the traffic is readable.
- Route names are UTF-8; payloads and option values are raw bytes. Treat all client-provided data as untrusted.
- `request_timeout` bounds async handler work, but cannot preempt a synchronous foreign callback while it is executing without yielding. A blocking C/Go callback occupies a Tokio worker.
- `write_timeout` bounds response writer operations. There is no separate general-purpose idle/read timeout or global in-flight byte budget.
- A slow channel reader can backpressure a broadcast, as described above.

## Compatibility and versioning

Three versions are independent:

| Surface | Current `master` | What changes it |
|---|---|---|
| Wire protocol | `MMA_VERSION = 1` | Incompatible frame/opcode semantics |
| Rust crate | `Cargo.toml` currently says `0.2.0` | Cargo package API and dependency version |
| Native C ABI | `MMA_ABI_VERSION = 3`; `mma_abi_version()` returns 3 | Exported symbols, structs, callback and lifetime contract |
| Go module | Root `go.mod`, Go 1.25.5 | Go package API and native binding contract |

The latest published GitHub release is `v0.2.1`, whose native library uses ABI 2. Current `master` uses ABI 3. The ABI 3 migration is breaking and requires rebuilding C/C++ consumers and using the matching Go package and native library. It does not itself change frame bytes, so `MMA_VERSION` remains `1`.

Before publishing the next release, align `Cargo.toml` (and `Cargo.lock`) with the intended release version. Because the ABI change is breaking and the project is pre-1.0, the appropriate next SemVer minor line is `0.3.0` (`v0.3.0` tag), after the release blockers below have been fixed.