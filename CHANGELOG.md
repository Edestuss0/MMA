# Changelog

**English** · [Русский](CHANGELOG.ru.md)

All notable changes to MMA are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions follow [Semantic Versioning](https://semver.org/); before `1.0.0`, a breaking API change increments the minor version.

Every entry states its impact on the compatibility surfaces separately:

| Mark | Surface | Meaning |
|---|---|---|
| **Wire** | `MMA_VERSION` and frame semantics | Bytes and semantics shared by peers |
| **Rust** | Rust crate public API | Public Rust types and functions |
| **ABI** | `libMMA` and `include/mma.h` | Native symbols, layouts, callbacks and ownership |
| **Go** | `github.com/Edestuss0/MMA/go` | Public Go API and Go/native contract |
| **CI** | Build and release workflow | Tests, native packages and GitHub Release publishing |

## [0.2.1] - [0.3.0]

### Added

- **Unified native request descriptor.** Added `MMA_OptionInfo`, a single `MMA_RequestInfo` and `MMA_ResponseInfo`. Route, channel and lifecycle callbacks now share one request representation; there is no separate legacy request object and no `Fast` request type. *ABI*
- **Runtime ABI version query.** Added `MMA_ABI_VERSION` and `mma_abi_version()`. The current ABI reports version `3`; the Go loader checks this before binding the rest of the native symbols. *ABI / Go*
- **Callback-scoped route completion.** Added opaque `MMA_CompletionToken` and `mma_request_complete(token, response)`. A route callback submits its response synchronously before returning. *ABI*
- **Unified Go `RequestInfo`.** The Go package exposes a single request type with `Route`, `Payload []byte` and `Options`; `Clone()` creates owned data for use after a callback. *Go*
- **Go response builder optimisations.** Added reusable callback storage, inline payload and option descriptor storage, overflow reuse and pointer-identity detection for ECHO payloads. *Go / performance*
- **Go async channel helpers.** Added async channel and lifecycle registration methods that clone request data before dispatching the callback on a goroutine. *Go*
- **Protocol test suite.** Added dedicated framing encode/decode tests under `tests/protocol/`; added `rand` as a development dependency for tests. *Rust / tests*

### Changed

- **C ABI 2 → ABI 3 — breaking.** Removed the retained `MMA_Request` API, `mma_request_retain/release`, request getters, opaque `MMA_Response`, response allocation/setter functions and the old completion-after-callback model. Replaced them with borrowed request/response descriptors and a callback-scoped completion token. *ABI*
- **One callback family replaces the split API.** Removed the old `Fast`/V2 exports and legacy callback registration paths. There is now one `MMA_RouteCallback`, one `MMA_ChannelCallback` and one request descriptor. *ABI*
- **Borrowed memory contract.** Request descriptor fields and all pointers reachable from them are valid only until the callback returns. `MMA_CompletionToken` is valid only in the route callback and thread that received it. It cannot be retained or used asynchronously. *ABI / Go*
- **Route completion is synchronous.** A route callback must call `mma_request_complete()` exactly once before returning. Long-running work cannot retain the token or defer completion. Channel/lifecycle callbacks remain notifications and do not produce route responses. *ABI / behaviour*
- **Response ownership and copy reduction.** Response buffers are copied during completion except when the payload pointer and length exactly match the original request payload; in that ECHO case the Rust side shares the original `Bytes` allocation. *ABI / performance*
- **Go callback model.** Synchronous route/channel callbacks execute directly on Tokio workers and must be short and non-blocking. `RequestInfo.Clone()` is required before retaining request data. Async channel/lifecycle helpers clone first and start a goroutine per callback; they are not a bounded worker pool. *Go / behaviour*
- **Go native loader.** The loader now requires ABI 3, resolves `mma_abi_version` first and rejects mismatched native libraries before attempting to bind other symbols. It can download/cache a versioned native release and verifies its SHA-256 checksum; `MMA_NATIVE_DIR` selects a local library. *Go*
- **Configuration.** Added `write_timeout` and `socket_backoff`; validation rejects zero timeout values and socket backoff greater than one second. `FramerConfig` rejects a zero `max_message_length`. *Rust / C ABI / Go*
- **Rust defaults.** `Config::default().max_connections` changed from `128_000` to `1_024`. The C ABI defaults remain independent: `max_connections=128_000`, `max_batch=16`, `max_in_flight=1_024`. *Rust / ABI*
- **Dynamic configuration restrictions.** Runtime updates now reject changes to bind address, connection/in-flight limits, batch size, drain/shutdown/write timeouts, socket backoff and TLS settings. Framing configuration and request timeout remain dynamically configurable. *Rust / ABI / Go*
- **Channel registration.** Channel ID `0` is reserved for broadcast and cannot be registered as a connection. Duplicate channel IDs are rejected rather than replacing an existing sender. *Rust / behaviour*
- **Route lookup.** Router keys now use `Bytes` rather than allocated `String` keys. *Rust / performance*
- **Network code organisation.** Split per-connection state/lifecycle handling into `network/context.rs`, request state dispatch into `network/handling.rs`, and writer/status helpers into `network/utils.rs`. *Rust / internal*
- **Framer encoding.** Encoder reserves an estimated buffer capacity, extends the header area before writing fields and uses a cached configuration; encode/decode tests were expanded. *Rust / performance and tests*
- **CI/release workflow.** Added Go tests and vet, native Go integration tests on Linux and Windows, C++ header checks, and four-target native release packaging with SHA-256 assets. *CI*

### Fixed

- Per-connection state transitions are handled in a dedicated connection context and serialized so fresh-state decisions cannot race each other. *Rust / behaviour*
- Channel registration is rolled back when channel-connect setup or its hook fails/panics. *Rust / behaviour*
- Channel queues unregister when the connection closes; duplicate channel IDs no longer overwrite an existing channel. *Rust / behaviour*
- Response writer now applies the configured `write_timeout`; accept errors use the configured socket backoff. *Rust / behaviour*
- Route and channel handler panics are contained by the request handling path and converted to internal-error behaviour where applicable. *Rust / behaviour*

### Migration notes

- Rebuild all C/C++ consumers with the ABI 3 `include/mma.h` and link them with the matching native library. Do not mix ABI 2 headers/libraries with ABI 3 bindings.
- Replace `MMA_Request *` plus `mma_request_get_info`/`retain`/`release` with the callback-scoped `const MMA_RequestInfo *` descriptor.
- Replace `MMA_Response *` construction (`mma_response_new`, setters, destroy) with a stack-owned `MMA_ResponseInfo` descriptor passed to `mma_request_complete`.
- Ensure every route callback calls `mma_request_complete` before returning. Do not retain or hand `MMA_CompletionToken` to another thread.
- In Go, use `RequestInfo`; call `Clone()` before retaining data or handing it to a goroutine. Do not use ABI 2 native binaries with the current Go package.
- Keep `MMA_VERSION` at `1` when only the native ABI changes; it identifies the wire protocol, not the FFI contract.

## [0.2.1] - 2026-11-14

Tag `v0.2.1` is the last published release before the ABI 3 migration.

### Added

- **Opaque request handles and explicit request lifetime.** Added `MMA_Request` as an opaque handle and `mma_request_retain` / `mma_request_release` to keep a request alive after its callback returns. Added `mma_request_get_info`, indexed option access (`mma_request_option_count`, `mma_request_option_at`) and `mma_request_is_cancelled`. *ABI*
- **Explicit asynchronous route completion.** Route callbacks now receive `MMA_Request *` and return `void`; C constructs a response using `mma_response_new`, setters and `mma_request_complete`. Completion can occur after the callback returns, provided the request was retained. Added `MMA_REQUEST_ALREADY_COMPLETED` and `MMA_REQUEST_CANCELLED`. *ABI*
- **Opaque response objects.** `MMA_Response` is now library-owned and opaque; payload and option setters copy the supplied buffers. `mma_request_complete` documents response ownership on success, duplicate completion and cancellation. *ABI*
- **Current C examples.** Both C examples demonstrate the opaque-handle API, route completion, channel/lifecycle notifications, `MMA_ServerHandle` and shutdown. The TLS example uses milliseconds for `tls_handshake_timeout`. *ABI / examples*
- Added `.gitattributes` with LF normalization for text files to keep cross-platform diffs stable. *Repository / tooling*

### Changed

- **C ABI — breaking redesign.** `MMA_Request` and `MMA_Response` are no longer public by-value structs. The old `MMA_Option`, `MMA_ChannelHandlerCallback`, callback-returned `MMA_Response`, `mma_server_route` alias and `MMA_RESPONSE_MESSAGE` name are removed/replaced. New callbacks return `void`; channel/lifecycle callbacks receive `MMA_Request *`, `connection_id` and mutable `user_data`. Recompile all C and C++ consumers with the current `include/mma.h`. *ABI*
- **C callback execution model.** Callbacks are called synchronously from the server's Tokio runtime tasks; they are not dispatched to `spawn_blocking`. A blocking C callback occupies a Tokio worker and cannot be forcibly interrupted by `request_timeout`. Applications that need blocking I/O or CPU work must retain the request and dispatch work to their own bounded executor. *ABI / behaviour*
- **Channel callbacks are notifications.** They do not produce a route response. `mma_request_complete` on a channel/lifecycle request returns `MMA_INVALID_ARGUMENT`, and the caller retains ownership of the response. *ABI*
- **Request/response ownership.** Each successful retain must be balanced by one release. Request-info and option pointers are borrowed and remain valid only while a request reference is held. Completion consumes the response for valid route requests on `MMA_OK`, `MMA_REQUEST_ALREADY_COMPLETED` and `MMA_REQUEST_CANCELLED`; on `MMA_INVALID_ARGUMENT`, the caller retains it. *ABI*
- **Options.** Duplicate option keys are now accepted by the encoder and decoder. Empty keys/values, truncated entries, wrong counts and trailing option bytes remain invalid. Applications that depended on uniqueness must enforce it themselves. *Wire (decoder validation)*
- **Framer encoder.** It now reserves the estimated frame capacity and explicitly extends the destination buffer to the header length before writing header fields. The Framer also starts with a cached copy of the current configuration. *Internal / performance and correctness*
- **Workflow.** CI now compiles the public C examples on Linux and Windows/MSVC and checks the header as C++ using opaque pointers rather than attempting to instantiate opaque request/response types. Native release packages remain available for Windows x86-64, Linux x86-64, macOS x86-64 and macOS arm64. *CI/release only*

### Fixed

- Corrected the TLS example's `tls_handshake_timeout` value to milliseconds (`10000` = 10 seconds).
- C examples ignore `SIGPIPE` on POSIX systems before serving connections, so a peer closing during a write does not terminate the example host process.
- Removed the unused `AHashSet` import from the Framer.
- Corrected the C API implementation comment that previously described callbacks as running away from the runtime thread; callback invocation is synchronous on Tokio workers.

### Migration notes

- Rebuild every C/C++ consumer with the new `include/mma.h` and link it to the matching `libMMA` binary. Do not mix a header from the previous snapshot with the current shared library.
- Replace by-value request access with `mma_request_get_info` and `mma_request_option_count` / `mma_request_option_at`.
- Replace route callbacks returning `MMA_Response` with `void` callbacks that call `mma_request_complete`.
- Use `mma_request_retain` before handing a request to another thread or executor; pair every successful retain with exactly one release.
- `mma_server_get_handle` is valid only after `mma_server_start` succeeds. Destroy the returned handle before destroying the server.


## [0.1.4] - 2026-11-07

Tag `v0.1.4` (commit `b6b8579`). Changes since `v0.1.3` (commit `95a5abb`). `MMA_VERSION` stays `1`.

### Changed

- **Channel delivery model — Rust, ABI (behaviour).** The shared `tokio::sync::broadcast` channel (1024 messages, filtered by `conn_id` in every connection) is replaced by `ChannelHub`: a table of one `mpsc` queue per channel connection, **256 messages** each.
  - A message for one `conn_id` goes only to that connection (hash lookup) instead of waking every channel connection.
  - Messages are no longer dropped with `Lagged`. When a queue is full the sender waits (`send_to_channel`) or gets an error (`try_send_to_channel`, C ABI).
  - An unknown `conn_id` is now an error (`"No such channel"`). A broadcast when no channel connection exists is now `Ok` (it was `Err`).
  - **Trade-off:** `send_to_channel(0, ..)` waits on each connection in turn. One client that does not read stalls the broadcast for all others. Measured on loopback with `examples/main_server`: one silent client, 64 KiB messages — a second client received 1322 of 3000 and then nothing, including a later small message.
- **Rust API (breaking).**
  - `ServerHandle::send_to_channel` is now `async fn(&self, id: u32, item: Response) -> Result<(), String>` (was a synchronous `Result<(), ()>`). Callers must `.await` it.
  - New `ServerHandle::try_send_to_channel(&self, id, item) -> Result<(), String>` that does not wait. With `id = 0` it tries every channel and returns `Partial broadcast: N/M channels accepted the message` on partial failure.
  - Removed `core::commands::ChannelSendedMessage`.
  - New public `core::server::ChannelHub` (`register`, `disconnect`, `send`, `try_send`).
- **C ABI (behaviour, signatures unchanged).** `mma_server_handle_send_to_channel` now uses the non-waiting path. It returns `MMA_SERVER_ERROR` for an unknown `conn_id`, a full queue (256) or a partly accepted broadcast. Callers that treated `MMA_OK` as "some subscriber exists" must review this.
- **Per-connection request limit removed.** The per-connection semaphore of 256 permits is now a one-permit semaphore that serialises connection-state decisions. The only in-flight cap is `max_in_flight` for the whole server, so one connection can use all of it.
- `ChannelConnect` with a wrong route: the `BadRequest` payload is now `"Route must match the opcode"` (was `"Route must be doesn't match by opcode"`). *Wire (text only)*
- `examples/main_server.rs` awaits `send_to_channel`.

### Fixed

- **`ChannelConnect` no longer allocates the channel before the route check** (known issue 1 of 0.1.3). A wrong route leaves nothing behind.
- **`CHANNEL_DISCONNECT` no longer gets a `NotFound` reply** (known issue 2 of 0.1.3). After the hook the channel is unregistered and the connection is closed without a response; the frame is not routed to channel handlers.
- **A closed connection unregisters its channel** on EOF, read error, shutdown and after `CHANNEL_DISCONNECT`. (The user-level disconnect hook still does not run on a dropped connection; see below.)
- **State race on a fresh connection.** The state decision for each frame is taken under a one-permit semaphore, so two frames can no longer both pass as `Fresh` (e.g. `Once` and `ChannelConnect`, or two `ChannelConnect`). Found by code reading; there is no automated race test.
- **Hook panics are contained.** A panic in the connect hook rolls back the channel registration and answers `InternalError`; a panic in the disconnect hook answers `InternalError`.
- A connect with an internal registration error answers `InternalError` instead of a half-open channel.
- Removed the debug `println!("connect, N")` on every channel connect.

## [0.1.3] - 2026-11-02

Tag `v0.1.3` (commit `95a5abb`). Changes since commit `432905c` ("added README"). `MMA_VERSION` is still `1`.

### Added

- **Connection lifecycle hooks** — user code that runs when a channel is opened and when a client closes it. *Rust, ABI*
  - Rust: `Router::register_on_channel_connect_handler(f)` and `Router::register_on_channel_disconnect_handler(f)`, with `f: Fn(Request, u32) -> impl Future<Output = ()>`. A repeated call replaces the hook. The dispatch methods `Router::on_channel_connect` / `on_channel_disconnect` are public.
  - C: `mma_server_register_on_channel_connect_handler` and `mma_server_register_on_channel_disconnect_handler` (same signature as `mma_server_register_channel_handler`, minus the route). Added to `mma.h` and exported by `libMMA`; the two symbols are the only ABI additions.
- **Reserved routes** `CHANNEL_CONNECT` and `CHANNEL_DISCONNECT`. `router::ReservedRoutes` is now `pub`, has a `CHANNEL_DISCONNECT` variant and implements `Display`. *Rust, Wire*
- `Request` implements `Clone`. *Rust*
- `examples/main_server.rs` shows both hooks (they push `Connect: …` / `Disconnect: …` messages to all channels).
- `mma_gui_client.py`: a Tkinter test client using only the Python standard library. It takes the full layout (`FramerConfig`), sends all three request opcodes, decodes responses and has a codec self-test.
- README (`README.md`, `README.ru.md`): §5.5 (reserved routes and hooks), hook examples for Rust and C, the new C functions, updated threading rules and repository layout. `CHANGELOG.md` and `CHANGELOG.ru.md`.
- GitHub Actions workflow `.github/workflows/native-release.yml`: on every push it runs `cargo test`, builds the release libraries, compiles the C example with `-Werror` and checks that `mma.h` compiles as C++. On `v*` tags it builds native packages for Windows x86-64, Linux x86-64, macOS x86-64 and macOS arm64 (library + `mma.h`, plus the MSVC import library on Windows, with SHA-256 files) and publishes a GitHub Release. The first version of the workflow compiled a `native-bridge/bridge.c` that is not on `master`; later commits removed that step.

### Changed

- **Wire — request semantics (not the frame layout):**
  - A `ChannelConnect` request must now carry the route `CHANNEL_CONNECT` (case-insensitive). Any other route gets `BadRequest` with the payload `"Route must be doesn't match by opcode"` and the connection stays `Fresh`. Clients that sent an arbitrary route must be updated.
  - A `ChannelMessage` with the route `CHANNEL_DISCONNECT` in `Channel` state runs the disconnect hook and then closes the connection (after the in-flight work drains). In `Fresh` state it gets `BadRequest` (`"Channel not connected"`).
  - `MMA_VERSION` was **not** bumped. The reserved-route semantic change was kept in wire version `1` and documented in the README.
- **ABI — callback execution model (behaviour, not signatures):** C callbacks (routes, channel handlers, hooks) now run on Tokio's blocking thread pool instead of async worker threads. At most `min(max_in_flight, 128)` run at once; the rest wait for a slot, and the wait counts against `request_timeout`. A callback that outlives `request_timeout` still holds its slot, and `mma_server_stop` waits for running callbacks, so it can exceed `shutdown_grace`. Callbacks that assumed a particular thread, or that were sensitive to the previous parallelism, must be reviewed. *ABI*
- **ABI — callback argument views:** the `MMA_Request` view for channel callbacks and hooks is built from the request itself (its real route string); for ordinary routes the content is unchanged. A non-`MMA_OK` return from a channel callback or hook is logged to stderr; it is still not sent to the client. *ABI*
- **ABI — argument checks:** `valid_slice` now also rejects lengths above `isize::MAX`; the router initialisation error is printed to stderr before `mma_server_start` returns `MMA_SERVER_ERROR`. *ABI*
- Internal (private) changes in `src/network/network.rs`: the per-connection loop has a `disconnect` cancellation token, and `handle_cmd` takes an extra disconnect closure and returns the channel id from the connect closure. No public item changed. The route callback now moves the response into the blocking task, which also removes a response leak when the request future is dropped before it runs (from reading the code; not measured).
- Formatting and `// SAFETY:` comments in `src/c_api.rs`; the unused `Ipv4Addr` import is removed.

### Fixed

- A synchronous C callback no longer blocks a Tokio async worker (see *Changed → ABI*). This removes the main starvation risk named in the previous README ("callbacks run on worker threads").

[0.3.0]: https://github.com/Edestuss0/MMA/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/Edestuss0/MMA/compare/v0.1.4...v0.2.1
[0.1.4]: https://github.com/Edestuss0/MMA/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/Edestuss0/MMA/compare/432905c...v0.1.3
