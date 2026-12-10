# MMA Go API

**Go bindings for the MMA server library.**

[English](README.md) · [Русский](README.ru.md) · [Main project documentation](../README.md)

The `cabi` package exposes the Rust MMA server through the native C ABI. It provides server construction, route and channel callbacks, TLS configuration, server-initiated channel messages, and runtime configuration updates.

The binding uses [`purego`](https://github.com/ebitengine/purego) to load and call the native library. It does not require CGO. The native library and the Go package must use the same C ABI version; this package currently requires **ABI 4**.

This document covers the Go server API. It does not define client-side protocol behavior.

## Contents

- [Requirements](#requirements)
- [Install the Go package](#install-the-go-package)
- [Native library discovery](#native-library-discovery)
- [Quick start](#quick-start)
- [Handlers](#handlers)
- [RequestInfo and memory ownership](#requestinfo-and-memory-ownership)
- [ResponseBuilder](#responsebuilder)
- [Channel handlers and lifecycle callbacks](#channel-handlers-and-lifecycle-callbacks)
- [ServerHandle](#serverhandle)
- [Configuration](#configuration)
- [TLS](#tls)
- [Lifecycle and shutdown](#lifecycle-and-shutdown)
- [Errors](#errors)
- [Public API reference](#public-api-reference)
- [Testing](#testing)

## Requirements

| Component | Requirement |
|---|---|
| Go | Go 1.25.5 or newer compatible with the module's `go` directive |
| Native library | MMA C ABI 4 |
| Go/native bridge | `purego` 0.11.2; CGO is not required |
| Automatic native binaries | Windows/amd64, Linux/amd64, macOS/amd64, macOS/arm64 |

The Go module is declared at the repository root as `github.com/Edestuss0/MMA`. The binding lives in the `go` subdirectory and is imported as `github.com/Edestuss0/MMA/go`; its package name is `cabi`.

## Install the Go package

The repository snapshot documented here is `0.3.0`, which is still marked **Unreleased** in the changelog. Run the command below after the `v0.3.0` tag has been published:

```bash
go get github.com/Edestuss0/MMA/go@v0.3.0
```

Before that release is available, use an exact repository commit that contains these Go bindings and matches the native library you intend to load. The Go source and native library must agree on ABI 4.

Import the package with an explicit alias:

```go
import cabi "github.com/Edestuss0/MMA/go"
```

## Native library discovery

The Go package loads one of these files:

| Platform | Native library |
|---|---|
| Linux | `libMMA.so` |
| macOS | `libMMA.dylib` |
| Windows | `MMA.dll` |

The loader searches in this order:

1. `MMA_NATIVE_DIR`, when set. The directory must contain the platform's native library file. If this variable is set but the file is missing, loading fails instead of falling back to a download.
2. The versioned user cache, if a suitable cached native library exists.
3. A matching GitHub native release asset. The loader downloads the archive and its `.sha256` file, verifies the SHA-256 checksum, and installs the library into the cache.

Environment variables:

| Variable | Behavior |
|---|---|
| `MMA_NATIVE_DIR` | Directory containing a locally built `libMMA.so`, `libMMA.dylib`, or `MMA.dll` |
| `MMA_NATIVE_VERSION` | Native release version/tag to load; `latest` selects the latest-release channel |
| `MMA_NATIVE_REFRESH=1` | Force a fresh download instead of using the cached artifact |

When `MMA_NATIVE_VERSION` is not set, the loader tries to obtain the Go module version from build information. If no usable module version is present (for example, a local replacement or development build), it uses `latest`.

The cache is stored below the operating system's user cache directory in `mma-network-protocol/<version>/<GOOS>-<GOARCH>/`.

### Use a locally built native library

From the repository root:

```bash
cargo build --locked --release --lib
MMA_NATIVE_DIR="$PWD/target/release" go test ./go
```

On Windows PowerShell:

```powershell
cargo build --locked --release --lib
$env:MMA_NATIVE_DIR = (Resolve-Path .\target\release).Path
go test ./go
```

The loader checks `mma_abi_version()` before binding the remaining native symbols. A mismatch produces an explicit ABI error; it is not safe to bypass that check or combine a different header/library/binding version.

## Quick start

This example creates a server with one route and starts it. It uses the native defaults as the baseline.

```go
package main

import (
    "log"
    "os"
    "os/signal"
    "syscall"

    cabi "github.com/Edestuss0/MMA/go"
)

func main() {
    config, err := cabi.DefaultServerConfig()
    if err != nil {
        log.Fatal(err)
    }

    config.BindIP = "127.0.0.1"
    config.Port = 8080

    server, err := cabi.NewServer(config)
    if err != nil {
        log.Fatal(err)
    }
    defer func() {
        if err := server.Close(); err != nil {
            log.Printf("close server: %v", err)
        }
    }()

    if err := server.RegisterRoute("echo", func(
        request *cabi.RequestInfo,
        response *cabi.ResponseBuilder,
    ) error {
        if err := response.SetStatus(cabi.StatusOK); err != nil {
            return err
        }
        return response.SetPayload(request.Payload)
    }); err != nil {
        log.Fatal(err)
    }

    if err := server.Start(); err != nil {
        log.Fatal(err)
    }

    port, err := server.BoundPort()
    if err != nil {
        log.Fatal(err)
    }
    log.Printf("MMA server listening on %s:%d", config.BindIP, port)

    stop := make(chan os.Signal, 1)
    signal.Notify(stop, os.Interrupt, syscall.SIGTERM)
    <-stop

    if err := server.Stop(); err != nil {
        log.Printf("stop server: %v", err)
    }
}
```

`DefaultServerConfig()` queries the native library, so the native library must be loadable before this call. Do not start from `cabi.ServerConfig{}` unless you intend to supply every required setting yourself.

The example defers `Close()` and calls `Stop()` on shutdown. `Stop()` joins the native runtime thread but keeps the wrapper allocated. `Close()` destroys the native server and releases callback registrations.

## Handlers

The package exposes two callback types:

```go
type RouteHandler func(
    request *RequestInfo,
    response *ResponseBuilder,
) error

type ChannelHandler func(
    request *RequestInfo,
    connectionID uint32,
) error
```

### Ordinary route

Register a route before calling `Start()`:

```go
err := server.RegisterRoute("uppercase", func(
    request *cabi.RequestInfo,
    response *cabi.ResponseBuilder,
) error {
    if err := response.SetStatus(cabi.StatusOK); err != nil {
        return err
    }

    text := string(request.Payload)
    return response.SetPayloadString(strings.ToUpper(text))
})
```

`Handle(route, handler)` is an alias for `RegisterRoute`.

A route handler runs synchronously inside the native callback path on a Tokio worker. Keep it short and non-blocking. Do not perform blocking I/O or lengthy CPU work in the callback. If the handler returns an error or panics, the Go callback bridge converts the failure to an internal-error response and logs the diagnostic with Go's standard `log` package.

### Callback registration rules

- Register all handlers before `Start()`.
- Route names must be non-empty valid UTF-8 strings, at most 255 bytes, and must not contain NUL.
- Duplicate names across ordinary routes and channel handlers are rejected during native router initialization at server start.
- The callback registry supports up to 65,535 active registrations. `ErrCallbackRegistryFull` is returned when that registry is exhausted.

## RequestInfo and memory ownership

`RequestInfo` is the single public request representation:

```go
type RequestInfo struct {
    ReqID   uint32
    Opcode  RequestOpcode
    Version uint8
    Route   string
    Payload []byte
    Options []Option
}
```

For synchronous route and channel callbacks, `Route`, `Payload`, and option strings are borrowed views into native request storage. They are valid only until the callback returns.

Treat `Payload` as read-only. Do not modify it, retain it, or pass it to a goroutine after the callback returns. The same lifetime rule applies to `Route` and `Options`.

Call `Clone()` before retaining request data or handing it to asynchronous work:

```go
func handler(request *cabi.RequestInfo, connectionID uint32) error {
    owned := request.Clone()

    go func() {
        processOwnedRequest(owned, connectionID)
    }()
    return nil
}
```

`Clone()` returns independently owned data. It copies payload, route, and option data into one byte arena rather than creating a separate byte allocation for each string. The returned `RequestInfo` can be retained and modified by the application.

### Callback execution model

Synchronous route/channel/lifecycle callbacks execute on a Tokio runtime worker. They are not automatically moved to a Go worker pool. A blocking handler can occupy a Tokio worker and reduce server throughput.

The explicit asynchronous channel/lifecycle registration methods clone the request before dispatching the handler on a Go goroutine. They create a goroutine per callback; they are not a bounded worker pool. Applications with high event volume should add their own bounded queue or worker pool.

## ResponseBuilder

A route handler receives a callback-scoped `*ResponseBuilder`. It is valid only during that handler invocation and must not be retained.

Methods:

| Method | Behavior |
|---|---|
| `SetStatus(opcode)` | Set the response status. The value must be a valid `ResponseOpcode`. |
| `SetRoute(route)` | Replace the response route; the route must be no longer than 255 bytes. |
| `SetPayload(payload)` | Set a byte payload. Small payloads (up to 128 bytes) use the builder's inline storage; an unchanged request payload can be forwarded without an extra Go copy. |
| `SetPayloadInline(payload)` | Copy a payload of at most 128 bytes into the builder's fixed inline buffer. |
| `SetPayloadString(payload)` | Set a string payload without first converting it to a new `[]byte`. |
| `AddOption(key, value)` | Add a non-empty option. Each key/value is limited to 65,535 bytes; at most 255 options are accepted. |

A new builder starts with `StatusOK` and the route copied from the incoming request. `SetStatus` is optional when a successful response is intended. The native server sets the response version itself; the Go `Response.Version` field is not used for server push.

The bridge commits the complete response in one native ABI call before the callback returns. Rust copies response data during that call, except that an exact echo of the original request payload can reuse the original Rust allocation. Do not mutate payload or option data concurrently with the completion call.

Example with a string response and option:

```go
func handler(request *cabi.RequestInfo, response *cabi.ResponseBuilder) error {
    if err := response.SetStatus(cabi.StatusOK); err != nil {
        return err
    }
    if err := response.SetPayloadString("accepted"); err != nil {
        return err
    }
    return response.AddOption("content-type", "text/plain")
}
```

## Channel handlers and lifecycle callbacks

A channel handler receives the borrowed request and the server-assigned connection ID:

```go
if err := server.RegisterChannelHandler("chat_send", func(
    request *cabi.RequestInfo,
    connectionID uint32,
) error {
    // Process the message. Clone request before retaining it or starting a goroutine.
    return nil
}); err != nil {
    log.Fatal(err)
}
```

The channel handler does not return a route response. A returned Go error is logged by the bridge; it is not sent to the peer as a normal response.

Synchronous lifecycle hooks:

```go
server.RegisterOnChannelConnectHandler(func(
    request *cabi.RequestInfo,
    connectionID uint32,
) error {
    log.Printf("channel connected: id=%d", connectionID)
    return nil
})

server.RegisterOnChannelDisconnectHandler(func(
    request *cabi.RequestInfo,
    connectionID uint32,
) error {
    log.Printf("channel disconnected: id=%d", connectionID)
    return nil
})
```

Asynchronous channel/lifecycle variants:

- `RegisterAsyncChannelHandler`
- `RegisterOnChannelConnectAsyncHandler`
- `RegisterOnChannelDisconnectAsyncHandler`

These wrappers clone `RequestInfo` before returning from the native callback and invoke the handler on a Go goroutine. They do not provide bounded concurrency or guaranteed delivery after process shutdown.

## ServerHandle

Acquire a separate handle after a successful `Start()`:

```go
handle, err := server.GetHandle()
if err != nil {
    return err
}
defer handle.Close()
```

### SendToChannel

```go
message := cabi.Response{
    ReqID:   0,
    Opcode:  cabi.StatusMessage,
    Route:   "notification",
    Payload: []byte("server notification"),
    Options: []cabi.Option{
        {Key: "source", Value: "server"},
    },
}

if err := handle.SendToChannel(connectionID, message); err != nil {
    return err
}
```

A non-zero `connectionID` targets one active channel. `connectionID == 0` broadcasts. The Go method calls the native non-blocking send path: it does not wait for a full channel queue. Unknown IDs, full queues, and partial broadcast failures are returned as errors.

The native implementation consumes/copies route, payload, and options during the call. Do not mutate the supplied slices or strings concurrently with `SendToChannel`. Concurrent sends are supported while the handle remains alive.

`Response.Version` is currently ignored by this path; the native server sets the response version. `ReqID`, `Opcode`, `Route`, `Payload`, and `Options` are used.

### ChangeConfig

```go
next := config
next.RequestTimeout = 15 * time.Second

if err := handle.ChangeConfig(next); err != nil {
    return err
}
```

The update must preserve startup-only values. The native server rejects changes to bind address, connection/in-flight limits, batch size, write timeout, socket backoff, drain/shutdown timeouts, and TLS settings. The Go handle preserves the TLS settings used when it was created.

The current server applies updates to the framing component and request timeout. Logging settings are not currently watched at runtime; do not use `ChangeConfig` as a live log-level control.

### Handle ownership

`ServerHandle` is independently owned. Close it only after operations that use it have completed. Do not call `handle.Close()` concurrently with `SendToChannel()` or `ChangeConfig()`; the hot path intentionally avoids a per-call mutex.

## Configuration

Always start from native defaults:

```go
config, err := cabi.DefaultServerConfig()
if err != nil {
    return err
}

config.BindIP = "0.0.0.0"
config.Port = 8080
config.MaxConnections = 128_000
```

`DefaultServerConfig()` and `DefaultFramerConfig()` query the native C ABI and require the native library to be loadable.

### ServerConfig fields

| Field | Go type | Purpose |
|---|---|---|
| `BindIP` | `string` | Local IP literal to bind. It must be non-empty and contain no NUL. DNS names are not resolved by the native layer. |
| `Port` | `uint16` | TCP port. `0` requests an OS-assigned port; call `BoundPort()` after `Start()`. |
| `MaxBatch` | `uint32` | Response batch size used by the native writer. |
| `MaxInFlight` | `uint32` | Server-wide limit for in-flight request work. |
| `MaxConnections` | `uint32` | Maximum number of accepted active connections. |
| `DrainTimeout` | `time.Duration` | Writer drain timeout. |
| `ShutdownGrace` | `time.Duration` | Grace period for outstanding work during shutdown. |
| `RequestTimeout` | `time.Duration` | Request handling timeout. |
| `WriteTimeout` | `time.Duration` | Response writer timeout. |
| `SocketBackoff` | `time.Duration` | Delay before retrying after an accept error. |
| `Framer` | `FramerConfig` | Settings passed to the native framing component. Start from defaults and keep the application clients consistent. |
| `LoggingConfig` | `LoggingConfig` | Initial Rust logging settings. See the main README's logging limitations. |

The native default values include:

| Field | Default |
|---|---:|
| `BindIP` / `Port` | `0.0.0.0:8080` |
| `MaxBatch` | `16` |
| `MaxInFlight` | `1_024` |
| `MaxConnections` | `128_000` |
| `DrainTimeout` | `2s` |
| `ShutdownGrace` | `10s` |
| `RequestTimeout` | `10s` |
| `WriteTimeout` | `10s` |
| `SocketBackoff` | `1ms` |
| `LoggingConfig.QueueCapacity` | `32_768` |
| `LoggingConfig.Enabled` | `true` |
| `LoggingConfig.Level` | `LogLevelWarn` |
| TLS | Disabled |

Durations are converted to the native units: the timeout values are represented in milliseconds, while socket backoff is represented in microseconds. Sub-unit values are truncated during conversion. The Rust validator rejects zero timeout values and a socket backoff greater than one second. Negative values are rejected by the Go converter.

`ServerConfig` is a Go-side configuration object, not a public mirror of the C struct. Do not use `unsafe` to pass it directly to native code; the package constructs the native descriptor internally.

### FramerConfig

`FramerConfig` mirrors the native server's framing settings at the Go API level. Use `DefaultFramerConfig()` or the `Framer` value returned by `DefaultServerConfig()` as the baseline. The binding normalizes an entirely zero-valued `BigBytesConfig` to the native default ordering; it does not fill in arbitrary missing fields in a partially specified `FramerConfig`.

This guide intentionally does not document the framing layout itself. If a non-default `FramerConfig` is used, configure the corresponding clients with the same application settings.

### LoggingConfig

```go
type LoggingConfig struct {
    QueueCapacity uint16
    Enabled       bool
    Level         LogLevel
    ShowTarget    bool
    Ansi          bool
    Lossy         bool
}
```

Available levels are `LogLevelError`, `LogLevelWarn`, `LogLevelInfo`, `LogLevelDebug`, and `LogLevelTrace`. `QueueCapacity` must be non-zero. The current native logging implementation has the WorkerGuard lifetime and runtime-update limitations described in the main project README; do not assume that `ChangeConfig` applies logging changes to a running process.

## TLS

Use `NewServerWithTLS` to create a TLS-enabled server:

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
```

`TLSConfig` fields:

- `CertificatePath`: path to the PEM certificate chain;
- `KeyPath`: path to the PEM private key;
- `HandshakeTimeout`: non-negative, non-zero timeout converted to milliseconds.

The files must be readable by the process loading the native library. The current Rust TLS configuration does not request client certificates. `ServerHandle.ChangeConfig()` preserves the TLS configuration used to create the handle; TLS changes require a server restart.

## Lifecycle and shutdown

Recommended order:

1. Call `DefaultServerConfig()`.
2. Modify the required fields.
3. Create the server with `NewServer()` or `NewServerWithTLS()`.
4. Register all routes, channel handlers, and lifecycle hooks.
5. Call `Start()` once.
6. Query `BoundPort()` and acquire `GetHandle()` when required.
7. On shutdown, call `Stop()` from an application-owned goroutine.
8. After stop completes, call `Server.Close()` to destroy the native object and release callback registrations.
9. Close separately acquired `ServerHandle` objects after no operation can still use them.

Important constraints:

- Do not register callbacks after `Start()`.
- Calling `Start()` more than once returns `ErrServerRunning`.
- `GetHandle()` is intended for use after successful `Start()`.
- Do not call `Stop()` or `Close()` from a route, channel, or lifecycle callback. Native shutdown must join the runtime thread and cannot safely join itself from that callback context. The native layer returns `ErrCallbackContext` in this situation.
- `Close()` is idempotent; still call it explicitly rather than relying on finalizers.
- Do not race `ServerHandle.Close()` with operations on that handle.

## Errors

Common sentinel errors:

| Error | Meaning |
|---|---|
| `ErrInvalidArgument` | Invalid argument or malformed input |
| `ErrInvalidConfig` | Configuration rejected |
| `ErrServer` | Native server operation failed |
| `ErrServerRunning` | Server was already started |
| `ErrClosed` | Server or handle is closed |
| `ErrCallback` | Route callback failed |
| `ErrRequestAlreadyCompleted` | Request completion was attempted more than once |
| `ErrRequestCancelled` | Request was cancelled or timed out |
| `ErrCallbackContext` | A stop/destroy operation was attempted from a native callback |
| `ErrCallbackRegistryFull` | 65,535 active callback registrations have been reached |
| `ErrIncomplete`, `ErrEncode`, `ErrDecode` | Errors reserved for codec/incomplete-data reporting |

Native status failures are returned as `*StatusError` with `Code` and `Message`. Use `errors.Is` to check the mapped sentinel:

```go
if err := server.Start(); err != nil {
    if errors.Is(err, cabi.ErrServerRunning) {
        // Handle duplicate Start.
    }
    return err
}
```

`ErrCGODisabled` is deprecated and retained for source compatibility; this binding uses `purego` and does not require CGO.

## Public API reference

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
(*cabi.ResponseBuilder).SetRoute(route string) error
(*cabi.ResponseBuilder).SetPayload(payload []byte) error
(*cabi.ResponseBuilder).SetPayloadInline(payload []byte) error
(*cabi.ResponseBuilder).SetPayloadString(payload string) error
(*cabi.ResponseBuilder).AddOption(key, value string) error
```

## Testing

From the repository root:

```bash
go test ./go
go vet ./go
```

The native integration tests use the actual Rust shared library and are built with the `native_integration` tag:

```bash
cargo build --locked --release --lib
MMA_NATIVE_DIR="$PWD/target/release" go test -tags native_integration ./go
```

The integration tests verify native defaults and exercise server construction and callback registration. The regular Go unit tests do not require a native library unless the test explicitly loads it.
