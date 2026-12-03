# MMA Go API (V2)

Go bindings for the MMA TCP server written in Rust. The package uses the Rust shared library through [`purego`](https://github.com/ebitengine/purego); it does not use `cgo`.

The API has one request representation: `RequestInfo`. Synchronous callbacks receive a zero-copy, callback-scoped view of the native request. Responses are completed through one V2 ABI call.

> **Native ABI compatibility is mandatory.** The Go package and `MMA.dll` / `libMMA.so` / `libMMA.dylib` must come from matching MMA source revisions. A Go package that expects the V2 symbols cannot work with an older native library, even if the library loads successfully.

## Contents

- [Requirements](#requirements)
- [Install the Go package](#install-the-go-package)
- [Build and select the native library](#build-and-select-the-native-library)
- [Quick start](#quick-start)
- [RequestInfo and memory ownership](#requestinfo-and-memory-ownership)
- [Route handlers and responses](#route-handlers-and-responses)
- [Channel handlers](#channel-handlers)
- [ServerHandle: sending and changing configuration](#serverhandle-sending-and-changing-configuration)
- [Configuration](#configuration)
- [TLS](#tls)
- [Lifecycle and shutdown](#lifecycle-and-shutdown)
- [Errors](#errors)
- [Performance characteristics](#performance-characteristics)
- [Testing](#testing)
- [Troubleshooting](#troubleshooting)

## Requirements

- Go 1.21 or newer.
- A native MMA shared library built for the current operating system and CPU architecture.
- A native library implementing the same V2 C ABI as this Go package.

Supported native targets in the current loader:

| OS | Architecture | Native library name |
|---|---|---|
| Windows | amd64 | `MMA.dll` |
| Linux | amd64 | `libMMA.so` |
| macOS | amd64 | `libMMA.dylib` |
| macOS | arm64 | `libMMA.dylib` |

The current loader does not publish binaries for other OS/architecture combinations.

## Install the Go package

The Go module path is `github.com/Edestuss0/MMA`; the package is in its `/go` subdirectory and its package name is `cabi`:

```go
import cabi "github.com/Edestuss0/MMA/go"
```

For a published release, select a tag that contains this V2 Go API **and** a matching native artifact:

```powershell
go get github.com/Edestuss0/MMA/go@<matching-version>
go mod tidy
```

## Quick start

This example starts a server with the native defaults, changes its listening address and port, and registers two one-shot routes:

- `ECHO` returns the original request payload using the zero-copy native `Bytes` path.
- `POW` parses an integer payload and an optional `pow` option.

```go
package main

import (
    "context"
    "fmt"
    "log"
    "os"
    "os/signal"
    "strconv"
    "strings"

    cabi "github.com/Edestuss0/MMA/go"
)

func main() {
    if err := run(); err != nil {
        log.Fatal(err)
    }
}

func run() error {
    // Read defaults from the native library. This also loads the DLL/.so.
    config, err := cabi.DefaultServerConfig()
    if err != nil {
        return fmt.Errorf("load native defaults: %w", err)
    }

    config.BindIP = "0.0.0.0"
    config.Port = 8080

    server, err := cabi.NewServer(config)
    if err != nil {
        return fmt.Errorf("create server: %w", err)
    }
    defer server.Close()

    if err := server.RegisterRoute("ECHO", echo); err != nil {
        return fmt.Errorf("register ECHO: %w", err)
    }
    if err := server.RegisterRoute("POW", pow); err != nil {
        return fmt.Errorf("register POW: %w", err)
    }

    if err := server.Start(); err != nil {
        return fmt.Errorf("start server: %w", err)
    }
    // Deferred calls run in reverse order: Stop runs before Close.
    defer server.Stop()

    port, err := server.BoundPort()
    if err != nil {
        return fmt.Errorf("get listening port: %w", err)
    }
    log.Printf("MMA server listening on %s:%d", config.BindIP, port)

    ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt)
    defer stop()
    <-ctx.Done()
    return nil
}

func echo(_ *cabi.RequestInfo, response *cabi.ResponseBuilder) error {
    // Rust clones the original Bytes allocation. No payload copy is needed.
    return response.SetPayloadFromRequest()
}

func pow(request *cabi.RequestInfo, response *cabi.ResponseBuilder) error {
    number, err := strconv.ParseInt(strings.TrimSpace(string(request.Payload)), 10, 32)
    if err != nil {
        if err := response.SetStatus(cabi.StatusBadRequest); err != nil {
            return err
        }
        return response.SetPayloadString("Invalid payload")
    }

    exponent := uint32(2)
    for _, option := range request.Options {
        if option.Key != "pow" {
            continue
        }
        value, parseErr := strconv.ParseUint(option.Value, 10, 32)
        if parseErr == nil {
            exponent = uint32(value)
        }
        break
    }

    result := powInt32(int32(number), exponent)
    return response.SetPayloadString(
        fmt.Sprintf("%d^%d = %d", number, exponent, result),
    )
}

func powInt32(base int32, exponent uint32) int32 {
    result := int32(1)
    for exponent != 0 {
        if exponent&1 != 0 {
            result *= base
        }
        exponent >>= 1
        if exponent != 0 {
            base *= base
        }
    }
    return result
}
```

Run the application:

```powershell
go run .
```

The example uses Go's signed `int32` arithmetic. As with ordinary Go integer arithmetic, overflow wraps; that can differ from a Rust debug build, where overflow may panic.

## RequestInfo and memory ownership

`RequestInfo` is the only public request type:

```go
type RequestInfo struct {
    ReqID   uint32
    Opcode  RequestOpcode
    Version uint8
    Route   string
    Payload []byte
    Options []Option
}

type Option struct {
    Key   string
    Value string
}
```

`Payload` is `[]byte`, so binary data can be processed directly. `Route`, option keys/values and `Payload` are views into Rust-owned request memory in synchronous callbacks.

### Synchronous callbacks: borrowed data

For `RegisterRoute`, `RegisterChannelHandler`, and synchronous lifecycle handlers:

- `RequestInfo` and all fields are valid only until the callback returns.
- Treat `Payload` as read-only. Do not mutate the slice.
- Do not retain `Payload`, `Route`, `Options`, or strings derived from them after the callback returns.
- Do not pass the borrowed request or its fields to a goroutine.
- Do not store `ResponseBuilder` or use it after the callback returns.

To keep the request, call `Clone()` before the callback returns:

```go
func onChannelMessage(request *cabi.RequestInfo, connectionID uint32) error {
    owned := request.Clone()
    go processLater(owned, connectionID)
    return nil
}
```

`Clone()` copies the payload, route and option strings into Go-owned storage. The clone may be retained and its `Payload` may be modified. A nil receiver returns nil.

### Asynchronous channel callbacks: owned data

`RegisterAsyncChannelHandler`, `RegisterOnChannelConnectAsyncHandler`, and `RegisterOnChannelDisconnectAsyncHandler` clone the request before returning from the native callback. The handler receives an owned `*RequestInfo` and may retain or modify it:

```go
if err := server.RegisterAsyncChannelHandler("CHAT", func(
    request *cabi.RequestInfo,
    connectionID uint32,
) error {
    // request is owned and safe to use after this function returns.
    goStoreMessage(request.Payload, connectionID)
    return nil
}); err != nil {
    return err
}
```

These async methods start a Go goroutine for each callback. They do **not** implement a bounded worker pool or backpressure. Under high load, use a bounded application-owned queue/pool and clone the request before enqueueing it from a synchronous callback.

There is intentionally no asynchronous route-handler method. A route response must be completed before the V2 route callback returns. Supporting asynchronous route work requires a native request-retain/deferred-completion contract; `RequestInfo.Clone()` alone only copies Go-visible request data and does not retain the native response handle.

### Request opcodes

```go
const (
    OpcodeChannel        RequestOpcode = 1
    OpcodeOnce           RequestOpcode = 2
    OpcodeChannelMessage RequestOpcode = 3
)
```

Use the decoded `Opcode`, `ReqID`, `Version`, `Route`, `Payload` and `Options` supplied in `RequestInfo`; do not try to reconstruct the frame header in Go.

## Route handlers and responses

A route handler has this signature:

```go
type RouteHandler func(
    request *RequestInfo,
    response *ResponseBuilder,
) error
```

Register a route before starting the server:

```go
err := server.RegisterRoute("ECHO", func(
    request *cabi.RequestInfo,
    response *cabi.ResponseBuilder,
) error {
    return response.SetPayloadFromRequest()
})
```

`Handle` is an alias for `RegisterRoute`:

```go
server.Handle("ECHO", echo)
```

Route names must be non-empty, valid UTF-8, no longer than 255 bytes, and must not contain NUL. A nil handler is rejected.

### ResponseBuilder methods

| Method | Behavior |
|---|---|
| `SetStatus(opcode)` | Sets the response opcode. |
| `SetPayload(payload)` | Sets a byte payload. If it is exactly the original borrowed request slice, the native path can reuse the original allocation. Other payloads up to 128 bytes are copied into the builder's inline buffer; larger payloads are read by Rust during synchronous completion. |
| `SetPayloadInline(payload)` | Copies up to 128 bytes into the builder's inline buffer. Returns `ErrInvalidArgument` for a larger payload. |
| `SetPayloadString(payload)` | Passes immutable string data without an intermediate `[]byte` conversion. Rust consumes/copies it during synchronous completion. |
| `AddOption(key, value)` | Adds a response option. |

The response builder is valid only during its route callback. All `Set*` methods return an error; check it and return it from the handler when appropriate.

### Response status codes

```go
const (
    StatusOK               ResponseOpcode = 1
    StatusBadRequest       ResponseOpcode = 2
    StatusUnauthorized     ResponseOpcode = 3
    StatusForbidden        ResponseOpcode = 4
    StatusNotFound         ResponseOpcode = 5
    StatusConflict         ResponseOpcode = 6
    StatusInternalError    ResponseOpcode = 7
    StatusMessage          ResponseOpcode = 8
    StatusShutdown         ResponseOpcode = 9
    StatusChannelConnected ResponseOpcode = 10
    StatusTimeout          ResponseOpcode = 11
)
```

A new `ResponseBuilder` starts with `StatusOK`. A handler that returns a non-nil error is logged and converted to an internal-error response. Handler panics are recovered and also become an internal-error response; do not use panics for normal control flow.

### Response options

Options are string key/value pairs:

```go
if err := response.AddOption("content-type", "application/octet-stream"); err != nil {
    return err
}
```

Option keys and values must be non-empty, cannot contain NUL, and cannot exceed 65,535 bytes each. A response may contain at most 255 options. The first eight native option descriptors are stored inline; larger sets use reusable overflow storage.

To read request options, iterate over `request.Options`:

```go
func findOption(options []cabi.Option, key string) (string, bool) {
    for _, option := range options {
        if option.Key == key {
            return option.Value, true
        }
    }
    return "", false
}
```

There is no separate native ABI getter for each option. The descriptor includes the option array in the single V2 request callback.

## Channel handlers

A channel route handler has this signature:

```go
type ChannelHandler func(request *RequestInfo, connectionID uint32) error
```

Register a channel route:

```go
if err := server.RegisterChannelHandler("SEND", func(
    request *cabi.RequestInfo,
    connectionID uint32,
) error {
    log.Printf("SEND from connection %d: %d bytes", connectionID, len(request.Payload))
    return nil
}); err != nil {
    return err
}
```

Channel handlers do not receive a `ResponseBuilder`. To send data to a channel connection, use a `ServerHandle` and `SendToChannel`.

### Connection lifecycle callbacks

Register optional connect/disconnect handlers:

```go
server.RegisterOnChannelConnectHandler(func(
    request *cabi.RequestInfo,
    connectionID uint32,
) error {
    log.Printf("connected: id=%d payload=%q", connectionID, request.Payload)
    return nil
})

server.RegisterOnChannelDisconnectHandler(func(
    request *cabi.RequestInfo,
    connectionID uint32,
) error {
    log.Printf("disconnected: id=%d", connectionID)
    return nil
})
```

Async alternatives are also available:

```go
server.RegisterOnChannelConnectAsyncHandler(handler)
server.RegisterOnChannelDisconnectAsyncHandler(handler)
```

Synchronous route, channel and lifecycle handlers execute inside the native callback on a Tokio worker. Keep them short and non-blocking. Do not perform blocking file/network I/O or long CPU work there. Errors from channel/lifecycle handlers are logged by the binding; they do not produce a route response.

## ServerHandle: sending and changing configuration

`GetHandle()` returns a separately owned native handle. Call it only after `Start()` succeeds:

```go
if err := server.Start(); err != nil {
    return err
}

handle, err := server.GetHandle()
if err != nil {
    return err
}
```

A handle can send a channel message:

```go
err = handle.SendToChannel(0, cabi.Response{
    Opcode:  cabi.StatusMessage,
    Payload: []byte("hello from Go"),
})
```

A `connectionID` of `0` broadcasts according to the native ABI contract. A non-zero ID targets the corresponding channel connection.

The `Response` structure is:

```go
type Response struct {
    Opcode  ResponseOpcode
    Version uint8
    ReqID   uint32
    Options []Option
    Payload []byte
}
```

The native server currently chooses the protocol version itself; the `Version` field is not used to override it. Set `Opcode`, `ReqID`, `Options` and `Payload` as needed. Prefer explicit opcodes rather than relying on zero-value behavior.

`SendToChannel` makes one V2 ABI call. The native library consumes the supplied Go payload and option data synchronously during the call; do not mutate the slices or strings concurrently with the call. Concurrent sends are supported by the native handle contract.

Change the server configuration through the handle:

```go
if err := handle.ChangeConfig(nextConfig); err != nil {
    return err
}
```

`ChangeConfig` preserves the TLS settings used when the handle was created. When changing framer parameters, keep the protocol configuration consistent with the clients that will communicate with the server.

**Ownership:** `ServerHandle` is independent from the `Server` wrapper and must also be closed. Do not call `handle.Close()` concurrently with `SendToChannel` or `ChangeConfig`. Shut down the server and wait for native callbacks to finish before closing the handle used by those callbacks.

## Configuration

Start from the native defaults rather than a zero-value `ServerConfig`:

```go
config, err := cabi.DefaultServerConfig()
if err != nil {
    return err
}

config.BindIP = "0.0.0.0"
config.Port = 8080
config.MaxBatch = 65535
config.MaxInFlight = 65535
config.MaxConnections = 128_000
```

`DefaultServerConfig()` and `DefaultFramerConfig()` query the native library. They therefore require the native library to be loadable.

### ServerConfig fields

| Field | Type | Meaning |
|---|---|---|
| `BindIP` | `string` | Local IP address to bind. Must be non-empty and contain no NUL. |
| `Port` | `uint16` | TCP listening port. `0` lets the OS select an available port; retrieve it with `BoundPort()`. |
| `MaxBatch` | `uint32` | Native server batch limit. |
| `MaxInFlight` | `uint32` | Native in-flight request limit. |
| `MaxConnections` | `uint32` | Maximum connection limit. |
| `Framer` | `FramerConfig` | Wire-protocol framing layout and limits. |
| `DrainTimeout` | `time.Duration` | Drain timeout; converted to milliseconds. |
| `ShutdownGrace` | `time.Duration` | Graceful-shutdown period; converted to milliseconds. |
| `RequestTimeout` | `time.Duration` | Request timeout; converted to milliseconds. |
| `WriteTimeout` | `time.Duration` | Write timeout; converted to milliseconds. |
| `SocketBackoff` | `time.Duration` | Socket backoff; converted to microseconds. |

Negative durations are rejected. Sub-millisecond values for the millisecond fields are truncated during conversion. The native library validates the complete configuration. Prefer changing only the fields you need on top of `DefaultServerConfig()`.

The current native defaults verified by the integration tests include:

- bind address `0.0.0.0:8080`;
- `MaxBatch = 16`;
- `MaxInFlight = 1024`;
- `MaxConnections = 128000`;
- `DrainTimeout = 2s`;
- `ShutdownGrace = 10s`;
- `RequestTimeout = 10s`;
- framer header length `29`;
- big-byte ordering `{OptionsLenOrder: 1, PayloadLenOrder: 2, ReqIDOrder: 3}`.

Other defaults should be read from `DefaultServerConfig()` rather than duplicated in application code.

### FramerConfig fields

```go
type FramerConfig struct {
    MaxMessageLength uint32
    OpcodePos        uint8
    VersionPos       uint8
    RouteLenPos      uint8
    RouteOrder       uint8
    PayloadOrder     uint8
    OptionsOrder     uint8
    OptionsCountPos  uint8
    OptionsKeyFirst  bool
    HeaderLength     uint8
    BigBytesConfig   BigBytesConfig
}

type BigBytesConfig struct {
    OptionsLenOrder uint8
    PayloadLenOrder uint8
    ReqIDOrder      uint8
}
```

These fields describe the wire layout expected by the Rust framer. They must match the client implementation exactly. Do not copy a configuration from another protocol version or change field offsets/order independently on the Go side.

If `BigBytesConfig` is entirely zero-valued, the binding normalizes it to `{1, 2, 3}`. It does not fill in arbitrary missing fields in a partially specified `FramerConfig`; use the complete configuration from `DefaultFramerConfig()` or `DefaultServerConfig()` as the baseline.

### Reconfigure the framer

To prepare a modified configuration, copy the current one and change the required fields:

```go
next := config
next.Framer.OptionsKeyFirst = false
next.Framer.HeaderLength = 35
next.Framer.BigBytesConfig = cabi.BigBytesConfig{
    OptionsLenOrder: 2,
    PayloadLenOrder: 1,
    ReqIDOrder:      3,
}

if err := handle.ChangeConfig(next); err != nil {
    return err
}
```

Only use alternate framing values when clients are also configured to use that layout.

## TLS

Create a TLS-enabled server with `NewServerWithTLS`:

```go
config, err := cabi.DefaultServerConfig()
if err != nil {
    return err
}
config.BindIP = "0.0.0.0"
config.Port = 8443

server, err := cabi.NewServerWithTLS(config, cabi.TLSConfig{
    CertificatePath:  "./certs/server.crt",
    KeyPath:          "./certs/server.key",
    HandshakeTimeout: 10 * time.Second,
})
if err != nil {
    return err
}
defer server.Close()
```

`TLSConfig` contains:

- `CertificatePath`: non-empty path to the certificate file;
- `KeyPath`: non-empty path to the private key file;
- `HandshakeTimeout`: non-negative timeout, converted to milliseconds.

The paths are interpreted by the native Rust library in the server process environment. Make sure the files exist and are readable by that process. `ServerHandle.ChangeConfig` preserves the TLS settings associated with the handle.

## Lifecycle and shutdown

Recommended lifecycle:

1. Load defaults and create the `Server`.
2. Register route, channel and lifecycle handlers.
3. Call `Start()` once.
4. Call `BoundPort()` and, when needed, `GetHandle()`.
5. On application shutdown, call `Stop()` from an application-owned goroutine.
6. Call `Server.Close()` to destroy the native server and release registered callback slots.
7. Close separately acquired `ServerHandle` objects after the server has stopped and callbacks can no longer use them.

Important constraints:

- Register callbacks before `Start()` as the normal lifecycle.
- Calling `Start()` more than once returns `ErrServerRunning`.
- `GetHandle()` is documented for use after `Start()` succeeds.
- Do not call `Stop()` or `Close()` from a route/channel/lifecycle callback. The native runtime may be waiting for the callback to return; the checked destroy API rejects callback-context destruction.
- `Server.Close()` is safe to call more than once. Still, explicitly close it rather than relying on the finalizer.
- Do not race `ServerHandle.Close()` with `SendToChannel()` or `ChangeConfig()`.

If handlers use a handle stored in application state, stop the server and let callbacks finish before closing that handle. Do not close it first while callbacks may still attempt channel sends.

## Errors

The package exposes sentinel errors for common failures:

| Error | Meaning |
|---|---|
| `ErrInvalidArgument` | Invalid argument or malformed public input. |
| `ErrInvalidConfig` | Native configuration rejected. |
| `ErrServer` | Native server operation failed. |
| `ErrServerRunning` | Server was already started. |
| `ErrClosed` | Server or handle is closed. |
| `ErrRequestAlreadyCompleted` | Native request was already completed. |
| `ErrRequestCancelled` | Request was cancelled or timed out. |
| `ErrCallbackContext` | Operation cannot join/destroy the server from a native callback. |
| `ErrCallbackRegistryFull` | Maximum number of active callback registrations reached (65,535). |

Native status errors are returned as `*StatusError` with `Code` and `Message`. Use `errors.Is` to test the mapped sentinel:

```go
if err := server.Start(); err != nil {
    if errors.Is(err, cabi.ErrServerRunning) {
        // Already started.
    }
    return err
}
```

`ErrIncomplete`, `ErrEncode`, and `ErrDecode` are also exposed for protocol-level error reporting where applicable.

## Performance characteristics

The synchronous route path is designed to keep ABI transitions and allocations low:

- one Rust-to-Go V2 callback carries the complete request descriptor;
- there are no per-field native request getters and no request `retain/release` calls;
- `RequestInfo.Payload` is a borrowed `[]byte` view and is not copied into Go;
- the response is submitted through one `mma_fast_request_complete` call;
- `SetPayloadFromRequest()` lets Rust clone the original `Bytes` allocation instead of copying the payload;
- `SetPayloadInline()` uses a fixed 128-byte response buffer;
- `ResponseBuilder` keeps the first eight option descriptors inline;
- request metadata keeps the first eight options inline in reusable callback storage.

For short CPU-only handlers such as ECHO and simple arithmetic, synchronous processing usually avoids unnecessary goroutine and queue overhead. For blocking I/O or expensive work, do not block a Tokio worker. Clone the request and use a bounded application-owned worker pool/queue. The built-in async channel registration methods create one goroutine per callback and do not impose a concurrency limit.

Benchmark results for Go-only adapter helpers do not represent end-to-end TCP throughput. Measure the complete server with the same native build, protocol configuration, connection count, payload, concurrency and workload on both implementations.

## Testing

From the MMA repository/module root:

```powershell
go test ./go
go test -race ./go
go vet ./go
go build ./...
```

The tests that exercise the real native library are behind the `native_integration` build tag. Run them only with a V2 native library built from the matching Rust source revision:

```powershell
$env:MMA_NATIVE_DIR = 'E:\projects\messanger\MMA\target\release'
go test -tags native_integration ./go
```

A successful ordinary Go unit test run does not prove that the installed DLL exports every V2 symbol. The native integration run is the relevant check for the real Rust ABI.

---

## Public API at a glance

### Constructors and defaults

```go
cabi.DefaultServerConfig() (cabi.ServerConfig, error)
cabi.DefaultFramerConfig() (cabi.FramerConfig, error)
cabi.NewServer(config cabi.ServerConfig) (*cabi.Server, error)
cabi.NewServerWithTLS(config cabi.ServerConfig, tls cabi.TLSConfig) (*cabi.Server, error)
```

### Server methods

```go
(*cabi.Server).RegisterRoute(route string, handler cabi.RouteHandler) error
(*cabi.Server).Handle(route string, handler cabi.RouteHandler) error
(*cabi.Server).RegisterChannelHandler(route string, handler cabi.ChannelHandler) error
(*cabi.Server).RegisterAsyncChannelHandler(route string, handler cabi.ChannelHandler) error
(*cabi.Server).RegisterOnChannelConnectHandler(handler cabi.ChannelHandler) error
(*cabi.Server).RegisterOnChannelDisconnectHandler(handler cabi.ChannelHandler) error
(*cabi.Server).RegisterOnChannelConnectAsyncHandler(handler cabi.ChannelHandler) error
(*cabi.Server).RegisterOnChannelDisconnectAsyncHandler(handler cabi.ChannelHandler) error
(*cabi.Server).Start() error
(*cabi.Server).BoundPort() (uint16, error)
(*cabi.Server).GetHandle() (*cabi.ServerHandle, error)
(*cabi.Server).Stop() error
(*cabi.Server).Close() error
```

### ServerHandle methods

```go
(*cabi.ServerHandle).SendToChannel(connectionID uint32, message cabi.Response) error
(*cabi.ServerHandle).ChangeConfig(config cabi.ServerConfig) error
(*cabi.ServerHandle).Close() error
```

### Request and response methods

```go
(*cabi.RequestInfo).Clone() *cabi.RequestInfo
(*cabi.ResponseBuilder).SetStatus(opcode cabi.ResponseOpcode) error
(*cabi.ResponseBuilder).SetPayload(payload []byte) error
(*cabi.ResponseBuilder).SetPayloadInline(payload []byte) error
(*cabi.ResponseBuilder).SetPayloadString(payload string) error
(*cabi.ResponseBuilder).AddOption(key, value string) error
```
