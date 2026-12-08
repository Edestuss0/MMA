#ifndef MMA_H
#define MMA_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ABI 3: unified callback-scoped RequestInfo API. */
#define MMA_ABI_VERSION 4u

/* Status codes returned by the library. */
enum {
    MMA_OK = 0,
    MMA_INVALID_ARGUMENT = -1,
    MMA_INVALID_CONFIG = -2,
    MMA_SERVER_ERROR = -3,
    MMA_SERVER_ALREADY_STARTED = -4,
    MMA_REQUEST_ALREADY_COMPLETED = -5,
    MMA_REQUEST_CANCELLED = -6,
    MMA_CALLBACK_CONTEXT = -7
};

/* ResponseOpcode values from src/core/commands.rs. */
enum {
    MMA_RESPONSE_OK = 1,
    MMA_RESPONSE_BAD_REQUEST = 2,
    MMA_RESPONSE_UNAUTHORIZED = 3,
    MMA_RESPONSE_FORBIDDEN = 4,
    MMA_RESPONSE_NOT_FOUND = 5,
    MMA_RESPONSE_CONFLICT = 6,
    MMA_RESPONSE_INTERNAL_ERROR = 7,
    MMA_RESPONSE_CHANNEL_MESSAGE = 8,
    MMA_RESPONSE_SHUTDOWN = 9,
    MMA_RESPONSE_CHANNEL_CONNECTED = 10,
    MMA_RESPONSE_TIMEOUT = 11
};

enum {
    LOG_LEVEL_ERROR = 1,
    lOG_LEVEL_WARN = 2,
    lOG_LEVEL_INFO = 3,
    lOG_LEVEL_DEBUG = 4,
    lOG_LEVEL_TRACE = 5
};

typedef struct MMA_LoggingConfig {
    uint16_t queue_capacity;
    uint8_t enabled;
    uint8_t level;
    uint8_t show_target;
    uint8_t ansi;
    uint8_t lossy;
} MMA_LoggingConfig;

/* Opaque library-owned objects. Never allocate these in C. */
typedef struct MMA_Server MMA_Server;
typedef struct MMA_ServerHandle MMA_ServerHandle;
/* Callback-scoped completion token. It exposes no request data. */
typedef struct MMA_CompletionToken MMA_CompletionToken;

typedef struct MMA_BigBytesConfig {
    uint8_t options_len_order;
    uint8_t payload_len_order;
    uint8_t req_id_order;
} MMA_BigBytesConfig;

typedef struct MMA_FramerConfig {
    uint32_t max_message_length;
    uint8_t opcode_pos;
    uint8_t version_pos;
    uint8_t route_len_pos;
    uint8_t route_order;
    uint8_t payload_order;
    uint8_t options_order;
    uint8_t options_count_pos;
    uint8_t options_key_first;
    uint8_t header_length;
    MMA_BigBytesConfig big_bytes_config;
} MMA_FramerConfig;

typedef struct MMA_TLSConfig {
    const char *tls_certificate_path;
    const char *tls_key_path;
    uint64_t tls_handshake_timeout; /* milliseconds */
} MMA_TLSConfig;

/* All *_timeout_ms fields are expressed in milliseconds. */
typedef struct MMA_ServerConfig {
    const char *bind_ip;
    const MMA_TLSConfig *tls_config;
    uint64_t drain_timeout_ms;
    uint64_t shutdown_grace_ms;
    uint64_t request_timeout_ms;
    uint64_t write_timeout_ms;
    uint64_t socket_backoff_us;
    MMA_FramerConfig framer;
    uint32_t max_batch;
    uint32_t max_in_flight;
    uint32_t max_connections;
    MMA_LoggingConfig logging_config;
    uint16_t port;
} MMA_ServerConfig;

/* A borrowed option descriptor. All bytes remain valid only in the callback. */
typedef struct MMA_OptionInfo {
    const uint8_t *key;
    const uint8_t *value;
    uint16_t key_len;
    uint16_t value_len;
} MMA_OptionInfo;

/*
 * The single request representation used by every route/channel callback.
 * All pointers, including option descriptors and their byte buffers, are
 * borrowed and valid only until the callback returns. Do not retain them.
 */
typedef struct MMA_RequestInfo {
    const uint8_t *route;
    const uint8_t *payload;
    const MMA_OptionInfo *options;
    uint32_t payload_len;
    uint32_t request_id;
    uint8_t route_len;
    uint8_t opcode;
    uint8_t version;
    uint8_t options_count;
} MMA_RequestInfo;

/* Response buffers are borrowed and copied/retained before the ABI call returns. */
typedef struct MMA_ResponseInfo {
    const uint8_t *route;
    const uint8_t *payload;
    const MMA_OptionInfo *options;
    uint32_t payload_len;
    uint8_t opcode;
    uint8_t route_len;
    uint8_t options_count;
} MMA_ResponseInfo;

/*
 * All callbacks execute synchronously on a Tokio runtime worker.
 * Route callbacks must call mma_request_complete exactly once before returning.
 * Channel/lifecycle callbacks are notifications and do not return a response.
 * Keep callbacks short and non-blocking. For longer channel work, use the Go
 * RegisterAsyncChannelHandler wrapper, which clones RequestInfo before return.
 * Do not throw C++ exceptions or unwind across a callback boundary.
 */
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

/*
 * Server configuration and lifecycle.
 *
 * Calls accessing the same MMA_Server (create/register/start/local_port/
 * get_handle/stop/destroy) must be externally serialized by the caller.
 * Do not destroy MMA_Server from one of its callbacks. A callback may request
 * stop, but a non-runtime thread must later call stop/destroy to join runtime.
 * MMA_ServerHandle is independently owned. Concurrent send/change_config calls
 * are supported while the handle remains alive; destruction must not race with
 * operations on that same handle.
 */
uint32_t mma_abi_version(void);
int32_t mma_server_config_default(MMA_ServerConfig *output);
int32_t mma_server_create(const MMA_ServerConfig *config, MMA_Server **output);
int32_t mma_server_register_route(
    MMA_Server *server, const uint8_t *route, size_t route_len,
    MMA_RouteCallback callback, void *user_data);
int32_t mma_server_register_channel_handler(
    MMA_Server *server, const uint8_t *route, size_t route_len,
    MMA_ChannelCallback callback, void *user_data);
int32_t mma_server_register_on_channel_connect_handler(
    MMA_Server *server, MMA_ChannelCallback callback, void *user_data);
int32_t mma_server_register_on_channel_disconnect_handler(
    MMA_Server *server, MMA_ChannelCallback callback, void *user_data);
int32_t mma_server_start(MMA_Server *server);
int32_t mma_server_local_port(const MMA_Server *server, uint16_t *port);
int32_t mma_server_stop(MMA_Server *server);
void mma_server_destroy(MMA_Server *server);
int32_t mma_server_destroy_checked(MMA_Server *server);

/* Complete one route request. token is valid only during its route callback. */
int32_t mma_request_complete(
    MMA_CompletionToken *token,
    const MMA_ResponseInfo *response);

/* Obtain a handle only after mma_server_start() returns MMA_OK. */
int32_t mma_server_get_handle(
    const MMA_Server *server,
    MMA_ServerHandle **output);
void mma_server_handle_destroy(MMA_ServerHandle *handle);
/* Non-blocking send. Payload/options are copied before return. conn_id == 0 broadcasts. */
int32_t mma_server_handle_send_to_channel(
    const MMA_ServerHandle *handle,
    uint32_t conn_id,
    uint32_t request_id,
    const MMA_ResponseInfo *message);
int32_t mma_server_handle_change_config(
    const MMA_ServerHandle *handle,
    const MMA_ServerConfig *config);

#ifdef __cplusplus
}
#endif

#endif /* MMA_H */
