#![allow(non_camel_case_types)]

use crate::config::config::{
    BigBytesConfig, BodyOrder, Config, FramerConfig, LogLevel, LoggingConfig, TlsConfig,
};
use crate::core::commands::{Request, Response, ResponseOpcode};
use crate::core::handle::ServerHandle;
use crate::core::router::Router;
use crate::core::server::Server;

use bytes::{Bytes, BytesMut};

use std::cell::{Cell, UnsafeCell};
use std::collections::HashSet;
use std::ffi::{CStr, c_char, c_void};
use std::mem::MaybeUninit;
use std::net::{IpAddr, SocketAddr};
use std::ptr;
use std::str::FromStr;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

// ============================================================
// ABI version and status codes
// ============================================================

const MMA_ABI_VERSION: u32 = 4;

pub const MMA_OK: i32 = 0;
pub const MMA_INVALID_ARGUMENT: i32 = -1;
pub const MMA_INVALID_CONFIG: i32 = -2;
pub const MMA_SERVER_ERROR: i32 = -3;
pub const MMA_SERVER_ALREADY_STARTED: i32 = -4;
pub const MMA_REQUEST_ALREADY_COMPLETED: i32 = -5;
pub const MMA_REQUEST_CANCELLED: i32 = -6;
pub const MMA_CALLBACK_CONTEXT: i32 = -7;

#[unsafe(no_mangle)]
pub extern "C" fn mma_abi_version() -> u32 {
    MMA_ABI_VERSION
}

// ============================================================
// Callback context
// ============================================================

thread_local! {
    static IN_MMA_NATIVE_CALLBACK: Cell<bool> = const { Cell::new(false) };
    static ACTIVE_COMPLETION_TOKEN: Cell<*mut MMA_CompletionToken> = const { Cell::new(ptr::null_mut()) };
}

struct NativeCallbackScope {
    previous: bool,
}

impl NativeCallbackScope {
    fn enter() -> Self {
        let previous = IN_MMA_NATIVE_CALLBACK.with(|active| active.replace(true));
        Self { previous }
    }
}

impl Drop for NativeCallbackScope {
    fn drop(&mut self) {
        IN_MMA_NATIVE_CALLBACK.with(|active| active.set(self.previous));
    }
}

fn in_native_callback() -> bool {
    IN_MMA_NATIVE_CALLBACK.with(Cell::get)
}

struct CompletionTokenScope {
    previous: *mut MMA_CompletionToken,
}

impl CompletionTokenScope {
    fn enter(token: *mut MMA_CompletionToken) -> Self {
        let previous = ACTIVE_COMPLETION_TOKEN.with(|active| active.replace(token));
        Self { previous }
    }
}

impl Drop for CompletionTokenScope {
    fn drop(&mut self) {
        ACTIVE_COMPLETION_TOKEN.with(|active| active.set(self.previous));
    }
}

fn is_active_completion_token(token: *mut MMA_CompletionToken) -> bool {
    ACTIVE_COMPLETION_TOKEN.with(|active| active.get() == token)
}

// ============================================================
// C ABI structures
// ============================================================

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MMA_BigBytesConfig {
    pub options_len_order: u8,
    pub payload_len_order: u8,
    pub req_id_order: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MMA_FramerConfig {
    pub max_message_length: u32,
    pub opcode_pos: u8,
    pub version_pos: u8,
    pub route_len_pos: u8,
    pub route_order: u8,
    pub payload_order: u8,
    pub options_order: u8,
    pub options_count_pos: u8,
    pub options_key_first: u8,
    pub header_length: u8,
    pub big_bytes_config: MMA_BigBytesConfig,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MMA_TLSConfig {
    pub tls_certificate_path: *const c_char,
    pub tls_key_path: *const c_char,
    pub tls_handshake_timeout: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MMA_LoggingConfig {
    queue_capacity: u16,
    enabled: u8,
    level: u8,
    show_target: u8,
    ansi: u8,
    lossy: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MMA_ServerConfig {
    pub bind_ip: *const c_char,
    pub tls_config: *const MMA_TLSConfig,
    pub drain_timeout_ms: u64,
    pub shutdown_grace_ms: u64,
    pub request_timeout_ms: u64,
    pub write_timeout_ms: u64,
    pub socket_backoff_us: u64,
    pub framer: MMA_FramerConfig,
    pub max_batch: u32,
    pub max_in_flight: u32,
    pub max_connections: u32,
    pub logging_config: MMA_LoggingConfig,
    pub port: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MMA_OptionInfo {
    pub key: *const u8,
    pub value: *const u8,
    pub key_len: u16,
    pub value_len: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MMA_RequestInfo {
    pub route: *const u8,
    pub payload: *const u8,
    pub options: *const MMA_OptionInfo,
    pub payload_len: u32,
    pub request_id: u32,
    pub route_len: u8,
    pub opcode: u8,
    pub version: u8,
    pub options_count: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MMA_ResponseInfo {
    pub route: *const u8,
    pub payload: *const u8,
    pub options: *const MMA_OptionInfo,
    pub payload_len: u32,
    pub opcode: u8,
    pub route_len: u8,
    pub options_count: u8,
}

/* Opaque. Valid only while its route callback is executing. */
#[repr(C)]
pub struct MMA_CompletionToken {
    _private: [u8; 0],
}

/* Opaque server handle. */
pub struct MMA_ServerHandle {
    inner: ServerHandle,
}

// ============================================================
// Callback types
// ============================================================

pub type MMA_RouteCallback =
    Option<extern "C" fn(*mut MMA_CompletionToken, *const MMA_RequestInfo, *mut c_void)>;

pub type MMA_ChannelCallback = Option<extern "C" fn(*const MMA_RequestInfo, u32, *mut c_void)>;

// ============================================================
// Internal request completion state
// ============================================================

/*
 * This is a stack object, not an independently retained request.
 * C/Go may use its opaque token only during the route callback.
 */
struct RequestCompletionState {
    request: Request,
    response: UnsafeCell<Option<Response>>,
    completed: Cell<bool>,
}

// ============================================================
// Registered callbacks
// ============================================================

struct RegisteredRoute {
    route: String,
    callback: extern "C" fn(*mut MMA_CompletionToken, *const MMA_RequestInfo, *mut c_void),
    user_data: usize,
}

struct RegisteredChannelHandler {
    route: String,
    callback: extern "C" fn(*const MMA_RequestInfo, u32, *mut c_void),
    user_data: usize,
}

struct RegisteredLifecycleHandler {
    callback: extern "C" fn(*const MMA_RequestInfo, u32, *mut c_void),
    user_data: usize,
}

// ============================================================
// Server
// ============================================================

pub struct MMA_Server {
    config: Config,
    bound_port: u16,
    routes: Vec<RegisteredRoute>,
    channel_handlers: Vec<RegisteredChannelHandler>,
    on_channel_connect_handler: Option<RegisteredLifecycleHandler>,
    on_channel_disconnect_handler: Option<RegisteredLifecycleHandler>,
    started: bool,
    stop: CancellationToken,
    thread: Option<JoinHandle<()>>,
    handle: Option<ServerHandle>,
}

// ============================================================
// Pointer/slice utilities
// ============================================================

fn valid_slice<T>(data: *const T, len: usize) -> bool {
    len == 0 || (!data.is_null() && isize::try_from(len).is_ok())
}

unsafe fn raw_slice<'a, T>(data: *const T, len: usize) -> &'a [T] {
    if len == 0 {
        &[]
    } else {
        // SAFETY: caller guarantees a readable, aligned C buffer of `len` items.
        unsafe { std::slice::from_raw_parts(data, len) }
    }
}

fn parse_route(route: *const u8, route_len: usize) -> Result<String, i32> {
    if route_len == 0 || route_len > u8::MAX as usize || !valid_slice(route, route_len) {
        return Err(MMA_INVALID_ARGUMENT);
    }
    let bytes = unsafe { raw_slice(route, route_len) };
    let text = std::str::from_utf8(bytes).map_err(|_| MMA_INVALID_ARGUMENT)?;
    if text.as_bytes().contains(&0) {
        return Err(MMA_INVALID_ARGUMENT);
    }
    Ok(text.to_owned())
}

// ============================================================
// Configuration conversion
// ============================================================

fn framer_config_from_c(config: MMA_FramerConfig) -> Option<FramerConfig> {
    if config.options_key_first > 1 {
        return None;
    }
    let body_order = match (
        config.route_order,
        config.payload_order,
        config.options_order,
    ) {
        (1, 2, 3) => BodyOrder::RoutePayloadOptions,
        (1, 3, 2) => BodyOrder::RouteOptionsPayload,
        (2, 1, 3) => BodyOrder::PayloadRouteOptions,
        (2, 3, 1) => BodyOrder::OptionsRoutePayload,
        (3, 1, 2) => BodyOrder::PayloadOptionsRoute,
        (3, 2, 1) => BodyOrder::OptionsPayloadRoute,
        _ => {
            return None;
        }
    };
    Some(FramerConfig {
        max_message_length: config.max_message_length,
        opcode_pos: config.opcode_pos,
        version_pos: config.version_pos,
        route_len_pos: config.route_len_pos,
        body_order: body_order,
        options_count_pos: config.options_count_pos,
        options_key_first: config.options_key_first != 0,
        header_length: config.header_length,
        big_bytes_config: BigBytesConfig {
            options_len_order: config.big_bytes_config.options_len_order,
            payload_len_order: config.big_bytes_config.payload_len_order,
            req_id_order: config.big_bytes_config.req_id_order,
        },
    })
}

fn framer_config_to_c(config: &FramerConfig) -> MMA_FramerConfig {
    let (route, payload, options) = match config.body_order {
        BodyOrder::RoutePayloadOptions => (1, 2, 3),
        BodyOrder::RouteOptionsPayload => (1, 3, 2),
        BodyOrder::PayloadRouteOptions => (2, 1, 3),
        BodyOrder::OptionsRoutePayload => (2, 3, 1),
        BodyOrder::PayloadOptionsRoute => (3, 1, 2),
        BodyOrder::OptionsPayloadRoute => (3, 2, 1),
    };
    MMA_FramerConfig {
        max_message_length: config.max_message_length,
        opcode_pos: config.opcode_pos,
        version_pos: config.version_pos,
        route_len_pos: config.route_len_pos,
        route_order: route,
        payload_order: payload,
        options_order: options,
        options_count_pos: config.options_count_pos,
        options_key_first: u8::from(config.options_key_first),
        header_length: config.header_length,
        big_bytes_config: MMA_BigBytesConfig {
            options_len_order: config.big_bytes_config.options_len_order,
            payload_len_order: config.big_bytes_config.payload_len_order,
            req_id_order: config.big_bytes_config.req_id_order,
        },
    }
}

fn config_from_c(config: &MMA_ServerConfig) -> Option<Config> {
    if config.bind_ip.is_null() {
        return None;
    }
    let ip_text = unsafe { CStr::from_ptr(config.bind_ip) }.to_str().ok()?;
    let ip = IpAddr::from_str(ip_text).ok()?;

    let tls_config = if config.tls_config.is_null() {
        None
    } else {
        let tls = unsafe { &*config.tls_config };
        if tls.tls_certificate_path.is_null() || tls.tls_key_path.is_null() {
            return None;
        }
        let certificate = unsafe { CStr::from_ptr(tls.tls_certificate_path) }
            .to_str()
            .ok()?
            .to_owned();
        let key = unsafe { CStr::from_ptr(tls.tls_key_path) }
            .to_str()
            .ok()?
            .to_owned();
        Some(TlsConfig {
            tls_certificate_path: certificate,
            tls_key_path: key,
            tls_handshake_timeout: Duration::from_millis(tls.tls_handshake_timeout),
        })
    };

    let log_c = config.logging_config;

    let log_level = match &log_c.level {
        1 => LogLevel::Error,
        2 => LogLevel::Warn,
        3 => LogLevel::Info,
        4 => LogLevel::Debug,
        5 => LogLevel::Trace,
        _ => {
            return None;
        }
    };

    let logging_config = LoggingConfig {
        enabled: if log_c.enabled != 0 && log_c.enabled != 1 {
            return None;
        } else {
            log_c.enabled == 1
        },
        level: log_level,
        ansi: if log_c.ansi != 0 && log_c.ansi != 1 {
            return None;
        } else {
            log_c.ansi == 1
        },
        lossy: if log_c.lossy != 0 && log_c.lossy != 1 {
            return None;
        } else {
            log_c.lossy == 1
        },
        queue_capacity: log_c.queue_capacity,
        show_target: if log_c.show_target != 0 && log_c.show_target != 1 {
            return None;
        } else {
            log_c.show_target == 1
        },
    };

    Some(Config {
        address: SocketAddr::new(ip, config.port),
        frame_config: framer_config_from_c(config.framer)?,
        max_batch: config.max_batch,
        max_connections: config.max_connections,
        max_in_flight: config.max_in_flight,
        drain_timeout: Duration::from_millis(config.drain_timeout_ms),
        shutdown_grace: Duration::from_millis(config.shutdown_grace_ms),
        request_timeout: Duration::from_millis(config.request_timeout_ms),
        write_timeout: Duration::from_millis(config.write_timeout_ms),
        socket_backoff: Duration::from_micros(config.socket_backoff_us),
        logging_config: logging_config,
        tls_config,
    })
}

// ============================================================
// Request descriptor construction
// ============================================================

fn option_info(option: &(Bytes, Bytes)) -> Result<MMA_OptionInfo, i32> {
    Ok(MMA_OptionInfo {
        key: option.0.as_ptr(),
        value: option.1.as_ptr(),
        key_len: u16::try_from(option.0.len()).map_err(|_| MMA_INVALID_ARGUMENT)?,
        value_len: u16::try_from(option.1.len()).map_err(|_| MMA_INVALID_ARGUMENT)?,
    })
}

/*
 * Options are normally <=8 and use an inline array. The wire format stores the
 * option count in one byte, so the larger case is bounded at 255 entries.
 * A stack buffer avoids allocating a descriptor Vec for larger requests.
 */
fn with_request_info<R>(
    request: &Request,
    callback: impl FnOnce(&MMA_RequestInfo) -> R,
) -> Result<R, i32> {
    let route_len = u8::try_from(request.route.len()).map_err(|_| MMA_INVALID_ARGUMENT)?;
    let payload_len = u32::try_from(request.payload.len()).map_err(|_| MMA_INVALID_ARGUMENT)?;
    let options_count = u8::try_from(request.options.len()).map_err(|_| MMA_INVALID_ARGUMENT)?;

    let make_info = |options: *const MMA_OptionInfo| MMA_RequestInfo {
        route: request.route.as_ptr(),
        payload: request.payload.as_ptr(),
        options,
        payload_len,
        request_id: request.headers.req_id,
        route_len,
        opcode: request.headers.opcode as u8,
        version: request.headers.version,
        options_count,
    };

    if options_count == 0 {
        return Ok(callback(&make_info(ptr::null())));
    }

    if options_count <= 8 {
        let empty = MMA_OptionInfo {
            key: ptr::null(),
            value: ptr::null(),
            key_len: 0,
            value_len: 0,
        };
        let mut inline = [empty; 8];

        for (slot, option) in inline.iter_mut().zip(request.options.iter()) {
            *slot = option_info(option)?;
        }

        let info = make_info(inline.as_ptr());
        return Ok(callback(&info));
    }

    let mut storage = MaybeUninit::<[MMA_OptionInfo; u8::MAX as usize]>::uninit();
    let options_ptr = storage.as_mut_ptr().cast::<MMA_OptionInfo>();

    for (index, option) in request.options.iter().enumerate() {
        let descriptor = option_info(option)?;
        // SAFETY: index is below 255 and each exposed slot is initialized once.
        unsafe { options_ptr.add(index).write(descriptor) };
    }

    let info = make_info(options_ptr);
    // Only the initialized prefix is exposed to the callback.
    Ok(callback(&info))
}
// ============================================================
// Response construction from a borrowed descriptor
// ============================================================

fn response_from_info(
    request_id: u32,
    info: &MMA_ResponseInfo,
    reusable_payload: Option<&Bytes>,
) -> Result<Response, i32> {
    let opcode = ResponseOpcode::from_number(info.opcode).ok_or(MMA_INVALID_ARGUMENT)?;
    let route_len = usize::from(info.route_len);
    let payload_len = usize::try_from(info.payload_len).map_err(|_| MMA_INVALID_ARGUMENT)?;
    let options_count = usize::from(info.options_count);

    if !valid_slice(info.route, route_len)
        || !valid_slice(info.payload, payload_len)
        || !valid_slice(info.options, options_count)
    {
        return Err(MMA_INVALID_ARGUMENT);
    }

    let route = if route_len == 0 {
        Bytes::new()
    } else {
        Bytes::copy_from_slice(unsafe { raw_slice(info.route, route_len) })
    };

    let mut response = Response::new(request_id, route);
    response.headers.opcode = opcode;

    if payload_len == 0 {
        response.payload = Bytes::new();
    } else if let Some(original) = reusable_payload {
        if original.len() == payload_len && original.as_ptr() == info.payload {
            // Exact ECHO: share the original Rust Bytes allocation.
            response.payload = original.clone();
        } else {
            response.payload =
                Bytes::copy_from_slice(unsafe { raw_slice(info.payload, payload_len) });
        }
    } else {
        response.payload = Bytes::copy_from_slice(unsafe { raw_slice(info.payload, payload_len) });
    }

    if options_count != 0 {
        let options = unsafe { raw_slice(info.options, options_count) };
        let mut total_bytes = 0usize;

        for option in options {
            let key_len = usize::from(option.key_len);
            let value_len = usize::from(option.value_len);

            if key_len == 0
                || value_len == 0
                || !valid_slice(option.key, key_len)
                || !valid_slice(option.value, value_len)
            {
                return Err(MMA_INVALID_ARGUMENT);
            }

            total_bytes = total_bytes
                .checked_add(key_len)
                .and_then(|size| size.checked_add(value_len))
                .ok_or(MMA_INVALID_ARGUMENT)?;
        }

        let mut arena = BytesMut::with_capacity(total_bytes);
        for option in options {
            let key_len = usize::from(option.key_len);
            let value_len = usize::from(option.value_len);
            arena.extend_from_slice(unsafe { raw_slice(option.key, key_len) });
            arena.extend_from_slice(unsafe { raw_slice(option.value, value_len) });
        }

        let mut bytes = arena.freeze();
        response.options.reserve(options_count);
        for option in options {
            let key = bytes.split_to(usize::from(option.key_len));
            let value = bytes.split_to(usize::from(option.value_len));
            response.options.push((key, value));
        }
    }

    Ok(response)
}
// ============================================================
// Unified callback invocation
// ============================================================

fn invoke_route(
    callback: extern "C" fn(*mut MMA_CompletionToken, *const MMA_RequestInfo, *mut c_void),
    request: Request,
    user_data: usize,
) -> Response {
    let request_id = request.headers.req_id;
    let route = request.route.clone();
    let state = RequestCompletionState {
        request,
        response: UnsafeCell::new(None),
        completed: Cell::new(false),
    };
    let token = (&state as *const RequestCompletionState)
        .cast_mut()
        .cast::<MMA_CompletionToken>();

    let callback_result = with_request_info(&state.request, |info| {
        let _scope = NativeCallbackScope::enter();
        let _completion_scope = CompletionTokenScope::enter(token);
        callback(token, info, user_data as *mut c_void);
    });

    if callback_result.is_err() {
        return Response::internal_error(request_id, route);
    }

    // Request data and the completion token are invalid after this point.
    let response = unsafe { (&mut *state.response.get()).take() };
    response.unwrap_or_else(|| Response::internal_error(request_id, route))
}

fn invoke_channel(
    callback: extern "C" fn(*const MMA_RequestInfo, u32, *mut c_void),
    request: Request,
    connection_id: u32,
    user_data: usize,
) {
    let _ = with_request_info(&request, |info| {
        let _scope = NativeCallbackScope::enter();
        callback(info, connection_id, user_data as *mut c_void);
    });
}

// ============================================================
// Router construction
// ============================================================

fn validate_registered_routes(
    routes: &[RegisteredRoute],
    channel_handlers: &[RegisteredChannelHandler],
) -> Result<(), String> {
    let mut seen = HashSet::with_capacity(routes.len() + channel_handlers.len());

    for route in routes.iter().map(|route| route.route.as_str()).chain(
        channel_handlers
            .iter()
            .map(|handler| handler.route.as_str()),
    ) {
        if !seen.insert(route) {
            return Err(format!("Duplicate route registration: {route:?}"));
        }
    }

    Ok(())
}

fn router_from_registrations(
    routes: &[RegisteredRoute],
    channel_handlers: &[RegisteredChannelHandler],
    on_connect: Option<&RegisteredLifecycleHandler>,
    on_disconnect: Option<&RegisteredLifecycleHandler>,
) -> Result<Router, String> {
    let mut router = Router::new();

    validate_registered_routes(routes, channel_handlers)?;

    for route in routes {
        let callback = route.callback;
        let user_data = route.user_data;
        router
            .register_route(
                route.route.clone(),
                move |request: Request, _response: Response| async move {
                    invoke_route(callback, request, user_data)
                },
            )
            .map_err(|error| format!("route {:?}: {error}", route.route))?;
    }

    for handler in channel_handlers {
        let callback = handler.callback;
        let user_data = handler.user_data;
        router
            .register_channel_handler(
                handler.route.clone(),
                move |request: Request, connection_id: u32| async move {
                    invoke_channel(callback, request, connection_id, user_data);
                },
            )
            .map_err(|error| format!("channel route {:?}: {error}", handler.route))?;
    }

    if let Some(handler) = on_connect {
        let callback = handler.callback;
        let user_data = handler.user_data;
        router.register_on_channel_connect_handler(
            move |request: Request, connection_id: u32| async move {
                invoke_channel(callback, request, connection_id, user_data);
            },
        );
    }

    if let Some(handler) = on_disconnect {
        let callback = handler.callback;
        let user_data = handler.user_data;
        router.register_on_channel_disconnect_handler(
            move |request: Request, connection_id: u32| async move {
                invoke_channel(callback, request, connection_id, user_data);
            },
        );
    }

    Ok(router)
}

// ============================================================
// Default configuration
// ============================================================

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_config_default(output: *mut MMA_ServerConfig) -> i32 {
    if output.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    let config = MMA_ServerConfig {
        bind_ip: c"0.0.0.0".as_ptr(),
        port: 8080,
        max_batch: 16,
        max_in_flight: 1024,
        framer: framer_config_to_c(&FramerConfig::default()),
        max_connections: 128_000,
        drain_timeout_ms: 2_000,
        shutdown_grace_ms: 10_000,
        request_timeout_ms: 10_000,
        write_timeout_ms: 10_000,
        socket_backoff_us: 1_000,
        logging_config: MMA_LoggingConfig {
            queue_capacity: 32768,
            enabled: 1,
            level: 2,
            show_target: 1,
            ansi: 0,
            lossy: 1,
        },
        tls_config: ptr::null(),
    };
    unsafe { *output = config };
    MMA_OK
}

// ============================================================
// Server creation and registration
// ============================================================

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_create(
    config: *const MMA_ServerConfig,
    output: *mut *mut MMA_Server,
) -> i32 {
    if output.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    unsafe { *output = ptr::null_mut() };
    if config.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    let Some(config) = config_from_c(unsafe { &*config }) else {
        return MMA_INVALID_CONFIG;
    };
    if config.frame_config.validate().is_err() || config.validate().is_err() {
        return MMA_INVALID_CONFIG;
    }

    let server = MMA_Server {
        bound_port: config.address.port(),
        config,
        routes: Vec::new(),
        channel_handlers: Vec::new(),
        on_channel_connect_handler: None,
        on_channel_disconnect_handler: None,
        started: false,
        stop: CancellationToken::new(),
        thread: None,
        handle: None,
    };
    unsafe { *output = Box::into_raw(Box::new(server)) };
    MMA_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_register_route(
    server: *mut MMA_Server,
    route: *const u8,
    route_len: usize,
    callback: MMA_RouteCallback,
    user_data: *mut c_void,
) -> i32 {
    if server.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    let server = unsafe { &mut *server };
    if server.started {
        return MMA_SERVER_ALREADY_STARTED;
    }
    let route = match parse_route(route, route_len) {
        Ok(route) => route,
        Err(error) => return error,
    };
    let Some(callback) = callback else {
        return MMA_INVALID_ARGUMENT;
    };
    server.routes.push(RegisteredRoute {
        route,
        callback,
        user_data: user_data as usize,
    });
    MMA_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_register_channel_handler(
    server: *mut MMA_Server,
    route: *const u8,
    route_len: usize,
    callback: MMA_ChannelCallback,
    user_data: *mut c_void,
) -> i32 {
    if server.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    let server = unsafe { &mut *server };
    if server.started {
        return MMA_SERVER_ALREADY_STARTED;
    }
    let route = match parse_route(route, route_len) {
        Ok(route) => route,
        Err(error) => return error,
    };
    let Some(callback) = callback else {
        return MMA_INVALID_ARGUMENT;
    };
    server.channel_handlers.push(RegisteredChannelHandler {
        route,
        callback,
        user_data: user_data as usize,
    });
    MMA_OK
}

unsafe fn register_lifecycle(
    server: *mut MMA_Server,
    callback: MMA_ChannelCallback,
    user_data: *mut c_void,
    on_connect: bool,
) -> i32 {
    if server.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    let server = unsafe { &mut *server };
    if server.started {
        return MMA_SERVER_ALREADY_STARTED;
    }
    let Some(callback) = callback else {
        return MMA_INVALID_ARGUMENT;
    };
    let registered = RegisteredLifecycleHandler {
        callback,
        user_data: user_data as usize,
    };
    if on_connect {
        server.on_channel_connect_handler = Some(registered);
    } else {
        server.on_channel_disconnect_handler = Some(registered);
    }
    MMA_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_register_on_channel_connect_handler(
    server: *mut MMA_Server,
    callback: MMA_ChannelCallback,
    user_data: *mut c_void,
) -> i32 {
    unsafe { register_lifecycle(server, callback, user_data, true) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_register_on_channel_disconnect_handler(
    server: *mut MMA_Server,
    callback: MMA_ChannelCallback,
    user_data: *mut c_void,
) -> i32 {
    unsafe { register_lifecycle(server, callback, user_data, false) }
}

// ============================================================
// Server startup
// ============================================================

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_start(server: *mut MMA_Server) -> i32 {
    if server.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    let server = unsafe { &mut *server };
    if server.started {
        return MMA_SERVER_ALREADY_STARTED;
    }

    let router = match router_from_registrations(
        &server.routes,
        &server.channel_handlers,
        server.on_channel_connect_handler.as_ref(),
        server.on_channel_disconnect_handler.as_ref(),
    ) {
        Ok(router) => router,
        Err(error) => {
            tracing::error!(
                error = %error,
                "MMA router initialization failed"
            );
            return MMA_SERVER_ERROR;
        }
    };

    let config = server.config.clone();
    let stop = server.stop.clone();
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(SocketAddr, ServerHandle), String>>(1);
    let (run_tx, run_rx) = mpsc::sync_channel::<()>(0);

    let thread = match thread::Builder::new()
        .name("mma-runtime".to_owned())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ =
                        ready_tx.send(Err(format!("Tokio runtime initialization failed: {error}")));
                    return;
                }
            };

            runtime.block_on(async move {
                let listener = match tokio::net::TcpListener::bind(config.address).await {
                    Ok(listener) => listener,
                    Err(error) => {
                        let _ = ready_tx.send(Err(format!("TCP bind failed: {error}")));
                        return;
                    }
                };
                let local_addr = match listener.local_addr() {
                    Ok(address) => address,
                    Err(error) => {
                        let _ =
                            ready_tx.send(Err(format!("Cannot obtain listener address: {error}")));
                        return;
                    }
                };
                let mut running_server = match Server::from_listener(config, listener) {
                    Ok(server) => server,
                    Err(error) => {
                        let _ =
                            ready_tx.send(Err(format!("Server initialization failed: {error}")));
                        return;
                    }
                };
                let handle = running_server.handle();
                if ready_tx.send(Ok((local_addr, handle))).is_err() {
                    return;
                }
                if run_rx.recv().is_err() {
                    return;
                }
                if let Err(error) = running_server.run_until(router, stop.cancelled()).await {
                    tracing::error!(
                        error = %error,
                        "MMA server stopped after an error"
                    );
                }
            });
        }) {
        Ok(thread) => thread,
        Err(error) => {
            tracing::error!(
                error = %error,
                "Failed to create MMA runtime thread"
            );
            return MMA_SERVER_ERROR;
        }
    };

    match ready_rx.recv() {
        Ok(Ok((local_addr, handle))) => {
            server.bound_port = local_addr.port();
            server.handle = Some(handle);
            server.thread = Some(thread);
            server.started = true;
            if run_tx.send(()).is_err() {
                server.started = false;
                server.handle = None;
                if let Some(thread) = server.thread.take() {
                    let _ = thread.join();
                }
                return MMA_SERVER_ERROR;
            }
            MMA_OK
        }
        Ok(Err(error)) => {
            tracing::error!(
                error = %error,
                "MMA server startup failed"
            );
            let _ = thread.join();
            MMA_SERVER_ERROR
        }
        Err(error) => {
            tracing::error!(
                error = %error,
                "MMA startup handshake failed"
            );
            let _ = thread.join();
            MMA_SERVER_ERROR
        }
    }
}

// ============================================================
// Route completion
// ============================================================

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_request_complete(
    token: *mut MMA_CompletionToken,
    response: *const MMA_ResponseInfo,
) -> i32 {
    if token.is_null() || response.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    // Check pointer identity before dereferencing it. This rejects calls from
    // another goroutine/thread, from a channel callback, or after route return.
    if !is_active_completion_token(token) {
        return MMA_CALLBACK_CONTEXT;
    }
    // SAFETY: the exact token is currently installed by invoke_route().
    let state = unsafe { &*token.cast::<RequestCompletionState>() };
    if state.completed.get() {
        return MMA_REQUEST_ALREADY_COMPLETED;
    }
    let response_info = unsafe { &*response };
    let built = match response_from_info(
        state.request.headers.req_id,
        response_info,
        Some(&state.request.payload),
    ) {
        Ok(response) => response,
        Err(status) => return status,
    };
    unsafe { *state.response.get() = Some(built) };
    state.completed.set(true);
    MMA_OK
}

// ============================================================
// Server handle
// ============================================================

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_get_handle(
    server: *const MMA_Server,
    output: *mut *mut MMA_ServerHandle,
) -> i32 {
    if server.is_null() || output.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    unsafe { *output = ptr::null_mut() };
    let server = unsafe { &*server };
    if !server.started || server.thread.as_ref().is_none_or(JoinHandle::is_finished) {
        return MMA_SERVER_ERROR;
    }
    let Some(handle) = server.handle.as_ref() else {
        return MMA_SERVER_ERROR;
    };
    let boxed = Box::new(MMA_ServerHandle {
        inner: handle.clone(),
    });
    unsafe { *output = Box::into_raw(boxed) };
    MMA_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_handle_destroy(handle: *mut MMA_ServerHandle) {
    if !handle.is_null() {
        unsafe { drop(Box::from_raw(handle)) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_handle_send_to_channel(
    handle: *const MMA_ServerHandle,
    conn_id: u32,
    request_id: u32,
    message: *const MMA_ResponseInfo,
) -> i32 {
    if handle.is_null() || message.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    let handle = unsafe { &*handle };
    let message_info = unsafe { &*message };
    let message = match response_from_info(request_id, message_info, None) {
        Ok(response) => response,
        Err(status) => return status,
    };
    match handle.inner.try_send_to_channel(conn_id, message) {
        Ok(()) => MMA_OK,
        Err(_) => MMA_SERVER_ERROR,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_handle_change_config(
    handle: *const MMA_ServerHandle,
    config: *const MMA_ServerConfig,
) -> i32 {
    if handle.is_null() || config.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    let handle = unsafe { &*handle };
    let Some(config) = config_from_c(unsafe { &*config }) else {
        return MMA_INVALID_CONFIG;
    };
    if config.frame_config.validate().is_err() || config.validate().is_err() {
        return MMA_INVALID_CONFIG;
    }
    match handle.inner.change_config(config) {
        Ok(()) => MMA_OK,
        Err(error) => {
            tracing::warn!(
                error = %error,
                "MMA config update failed"
            );
            MMA_SERVER_ERROR
        }
    }
}

// ============================================================
// Local port and shutdown
// ============================================================

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_local_port(server: *const MMA_Server, port: *mut u16) -> i32 {
    if server.is_null() || port.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    unsafe { *port = (*server).bound_port };
    MMA_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_stop(server: *mut MMA_Server) -> i32 {
    if server.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    let server = unsafe { &mut *server };
    let Some(thread_ref) = server.thread.as_ref() else {
        return MMA_OK;
    };
    if in_native_callback() || thread_ref.thread().id() == thread::current().id() {
        server.stop.cancel();
        return MMA_CALLBACK_CONTEXT;
    }
    server.stop.cancel();
    let Some(thread) = server.thread.take() else {
        return MMA_OK;
    };
    let result = thread.join();
    server.handle = None;
    if result.is_err() {
        return MMA_SERVER_ERROR;
    }
    MMA_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_destroy_checked(server: *mut MMA_Server) -> i32 {
    if server.is_null() {
        return MMA_INVALID_ARGUMENT;
    }
    if in_native_callback() {
        unsafe { (*server).stop.cancel() };
        return MMA_CALLBACK_CONTEXT;
    }
    let status = unsafe { mma_server_stop(server) };
    if status != MMA_OK {
        return status;
    }
    unsafe { drop(Box::from_raw(server)) };
    MMA_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mma_server_destroy(server: *mut MMA_Server) {
    if !server.is_null() {
        let _ = unsafe { mma_server_destroy_checked(server) };
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod abi_layout_tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};

    #[test]
    fn c_abi_struct_sizes_and_alignments_match_header() {
        assert_eq!(size_of::<MMA_BigBytesConfig>(), 3);
        assert_eq!(align_of::<MMA_BigBytesConfig>(), 1);

        assert_eq!(size_of::<MMA_FramerConfig>(), 16);
        assert_eq!(align_of::<MMA_FramerConfig>(), 4);

        assert_eq!(size_of::<MMA_TLSConfig>(), 24);
        assert_eq!(align_of::<MMA_TLSConfig>(), 8);

        assert_eq!(size_of::<MMA_ServerConfig>(), 96);
        assert_eq!(align_of::<MMA_ServerConfig>(), 8);

        assert_eq!(size_of::<MMA_OptionInfo>(), 24);
        assert_eq!(align_of::<MMA_OptionInfo>(), 8);

        assert_eq!(size_of::<MMA_RequestInfo>(), 40);
        assert_eq!(align_of::<MMA_RequestInfo>(), 8);

        assert_eq!(size_of::<MMA_ResponseInfo>(), 32);
        assert_eq!(align_of::<MMA_ResponseInfo>(), 8);
    }

    #[test]
    fn c_abi_field_offsets_match_header() {
        assert_eq!(offset_of!(MMA_BigBytesConfig, options_len_order), 0);
        assert_eq!(offset_of!(MMA_BigBytesConfig, payload_len_order), 1);
        assert_eq!(offset_of!(MMA_BigBytesConfig, req_id_order), 2);

        assert_eq!(offset_of!(MMA_FramerConfig, max_message_length), 0);
        assert_eq!(offset_of!(MMA_FramerConfig, opcode_pos), 4);
        assert_eq!(offset_of!(MMA_FramerConfig, big_bytes_config), 13);

        assert_eq!(offset_of!(MMA_TLSConfig, tls_certificate_path), 0);
        assert_eq!(offset_of!(MMA_TLSConfig, tls_key_path), 8);
        assert_eq!(offset_of!(MMA_TLSConfig, tls_handshake_timeout), 16);

        assert_eq!(offset_of!(MMA_ServerConfig, bind_ip), 0);
        assert_eq!(offset_of!(MMA_ServerConfig, tls_config), 8);
        assert_eq!(offset_of!(MMA_ServerConfig, drain_timeout_ms), 16);
        assert_eq!(offset_of!(MMA_ServerConfig, shutdown_grace_ms), 24);
        assert_eq!(offset_of!(MMA_ServerConfig, request_timeout_ms), 32);
        assert_eq!(offset_of!(MMA_ServerConfig, write_timeout_ms), 40);
        assert_eq!(offset_of!(MMA_ServerConfig, socket_backoff_us), 48);
        assert_eq!(offset_of!(MMA_ServerConfig, framer), 56);
        assert_eq!(offset_of!(MMA_ServerConfig, max_batch), 72);
        assert_eq!(offset_of!(MMA_ServerConfig, max_in_flight), 76);
        assert_eq!(offset_of!(MMA_ServerConfig, max_connections), 80);
        assert_eq!(offset_of!(MMA_ServerConfig, port), 92);

        assert_eq!(offset_of!(MMA_OptionInfo, key), 0);
        assert_eq!(offset_of!(MMA_OptionInfo, value), 8);
        assert_eq!(offset_of!(MMA_OptionInfo, key_len), 16);
        assert_eq!(offset_of!(MMA_OptionInfo, value_len), 18);

        assert_eq!(offset_of!(MMA_RequestInfo, route), 0);
        assert_eq!(offset_of!(MMA_RequestInfo, payload), 8);
        assert_eq!(offset_of!(MMA_RequestInfo, options), 16);
        assert_eq!(offset_of!(MMA_RequestInfo, payload_len), 24);
        assert_eq!(offset_of!(MMA_RequestInfo, request_id), 28);
        assert_eq!(offset_of!(MMA_RequestInfo, route_len), 32);
        assert_eq!(offset_of!(MMA_RequestInfo, opcode), 33);
        assert_eq!(offset_of!(MMA_RequestInfo, version), 34);
        assert_eq!(offset_of!(MMA_RequestInfo, options_count), 35);

        assert_eq!(offset_of!(MMA_ResponseInfo, route), 0);
        assert_eq!(offset_of!(MMA_ResponseInfo, payload), 8);
        assert_eq!(offset_of!(MMA_ResponseInfo, options), 16);
        assert_eq!(offset_of!(MMA_ResponseInfo, payload_len), 24);
        assert_eq!(offset_of!(MMA_ResponseInfo, opcode), 28);
        assert_eq!(offset_of!(MMA_ResponseInfo, route_len), 29);
        assert_eq!(offset_of!(MMA_ResponseInfo, options_count), 30);
    }
}
