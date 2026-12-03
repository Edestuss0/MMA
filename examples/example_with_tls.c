/*
 * MMA C ABI 3 example. This file is intentionally self-contained: it does
 * not include or depend on a project-specific common implementation header.
 */

#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif

#include "mma.h"

#include <errno.h>
#include <inttypes.h>
#include <limits.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <stdatomic.h>
#include <unistd.h>
#endif

#define MMA_EXAMPLE_DEFAULT_PORT 8080u
#define MMA_EXAMPLE_MAX_MESSAGE (10u * 1000u * 1000u)
#define MMA_EXAMPLE_TLS_HANDSHAKE_TIMEOUT_MS UINT64_C(10000)

typedef struct MMAExampleContext {
#ifdef _WIN32
    PVOID volatile handle;
#else
    _Atomic(MMA_ServerHandle *) handle;
#endif
    uint16_t port;
    const MMA_TLSConfig *tls_config;
} MMAExampleContext;

#ifdef _WIN32
static volatile LONG mma_example_stop_requested = 0;
#else
static volatile sig_atomic_t mma_example_stop_requested = 0;
#endif

#ifdef _WIN32
static BOOL WINAPI mma_example_console_handler(DWORD signal_type)
{
    switch (signal_type) {
        case CTRL_C_EVENT:
        case CTRL_BREAK_EVENT:
        case CTRL_CLOSE_EVENT:
        case CTRL_SHUTDOWN_EVENT:
            (void)InterlockedExchange(&mma_example_stop_requested, 1);
            return TRUE;
        default:
            return FALSE;
    }
}
#else
static void mma_example_signal_handler(int signal_number)
{
    (void)signal_number;
    mma_example_stop_requested = 1;
}
#endif

static void mma_example_reset_stop_requested(void)
{
#ifdef _WIN32
    (void)InterlockedExchange(&mma_example_stop_requested, 0);
#else
    mma_example_stop_requested = 0;
#endif
}

static int mma_example_should_stop(void)
{
#ifdef _WIN32
    return InterlockedCompareExchange(&mma_example_stop_requested, 0, 0) != 0;
#else
    return mma_example_stop_requested != 0;
#endif
}

static int mma_example_install_shutdown_handlers(void)
{
#ifdef _WIN32
    if (!SetConsoleCtrlHandler(mma_example_console_handler, TRUE)) {
        fprintf(stderr, "SetConsoleCtrlHandler failed: %lu\n",
                (unsigned long)GetLastError());
        return 0;
    }
#else
    struct sigaction action;
    memset(&action, 0, sizeof(action));
    action.sa_handler = mma_example_signal_handler;

    if (sigemptyset(&action.sa_mask) != 0 ||
        sigaction(SIGINT, &action, NULL) != 0 ||
        sigaction(SIGTERM, &action, NULL) != 0) {
        perror("install signal handlers");
        return 0;
    }
#endif
    return 1;
}

static void mma_example_remove_shutdown_handlers(void)
{
#ifdef _WIN32
    (void)SetConsoleCtrlHandler(mma_example_console_handler, FALSE);
#endif
}

static MMA_ServerHandle *mma_example_get_handle(const MMAExampleContext *context)
{
    if (context == NULL) {
        return NULL;
    }
#ifdef _WIN32
    return (MMA_ServerHandle *)InterlockedCompareExchangePointer(
        &((MMAExampleContext *)context)->handle, NULL, NULL);
#else
    return atomic_load_explicit(&context->handle, memory_order_acquire);
#endif
}

static void mma_example_set_handle(MMAExampleContext *context,
                                   MMA_ServerHandle *handle)
{
#ifdef _WIN32
    (void)InterlockedExchangePointer(&context->handle, (PVOID)handle);
#else
    atomic_store_explicit(&context->handle, handle, memory_order_release);
#endif
}

/*
 * Build the same wire-format profile and operational limits as the Rust
 * example. The same values are applied during CHANGE because the native
 * handle permits Framer updates but rejects changes to other server settings.
 */
static int mma_example_fill_config(MMA_ServerConfig *config,
                                   uint16_t port,
                                   const MMA_TLSConfig *tls_config,
                                   int changed_framer)
{
    int32_t rc;

    if (config == NULL) {
        return 0;
    }

    rc = mma_server_config_default(config);
    if (rc != MMA_OK) {
        fprintf(stderr, "mma_server_config_default: %d\n", (int)rc);
        return 0;
    }

    config->bind_ip = "0.0.0.0";
    config->port = port;
    config->max_batch = 65535u;
    config->max_in_flight = 65535u;
    config->max_connections = 128000u;
    config->drain_timeout_ms = 2000u;
    config->shutdown_grace_ms = 10000u;
    config->request_timeout_ms = 10000u;
    config->write_timeout_ms = 10000u;
    config->socket_backoff_us = 1000u;
    config->tls_config = tls_config;

    config->framer.max_message_length = MMA_EXAMPLE_MAX_MESSAGE;
    config->framer.opcode_pos = 1;
    config->framer.version_pos = 4;
    config->framer.route_len_pos = 6;
    config->framer.route_order = 3;
    config->framer.payload_order = 1;
    config->framer.options_order = 2;
    config->framer.options_count_pos = 7;
    config->framer.options_key_first = changed_framer ? 0u : 1u;
    config->framer.header_length = changed_framer ? 35u : 29u;

    config->framer.big_bytes_config.options_len_order = changed_framer ? 2u : 1u;
    config->framer.big_bytes_config.payload_len_order = changed_framer ? 1u : 2u;
    config->framer.big_bytes_config.req_id_order = 3u;

    return 1;
}

/*
 * ABI 3: token, request and all request buffers are callback-scoped.
 * The response descriptor is consumed synchronously by mma_request_complete.
 */
static int mma_example_complete_response(MMA_CompletionToken *token,
                                          uint8_t opcode,
                                          const uint8_t *payload,
                                          size_t payload_len)
{
    MMA_ResponseInfo response;
    int32_t rc;

    if (token == NULL || (payload == NULL && payload_len != 0u)) {
        fprintf(stderr, "complete_response: invalid argument\n");
        return 0;
    }

    memset(&response, 0, sizeof(response));
    response.opcode = opcode;
    response.payload = payload;
    response.payload_len = payload_len;

    rc = mma_request_complete(token, &response);
    if (rc != MMA_OK) {
        fprintf(stderr, "mma_request_complete: %d\n", (int)rc);
        return 0;
    }
    return 1;
}

static int mma_example_is_ascii_space(uint8_t value)
{
    return value == (uint8_t)' ' || value == (uint8_t)'\t' ||
           value == (uint8_t)'\n' || value == (uint8_t)'\r' ||
           value == (uint8_t)'\f' || value == (uint8_t)'\v';
}

static int mma_example_parse_i32(const uint8_t *data,
                                 size_t len,
                                 int32_t *output)
{
    size_t index = 0;
    int negative = 0;
    uint64_t value = 0;
    uint64_t limit;
    int64_t signed_value;

    if (data == NULL || output == NULL) {
        return 0;
    }

    while (index < len && mma_example_is_ascii_space(data[index])) {
        ++index;
    }

    if (index < len &&
        (data[index] == (uint8_t)'+' || data[index] == (uint8_t)'-')) {
        negative = data[index] == (uint8_t)'-';
        ++index;
    }

    if (index >= len ||
        data[index] < (uint8_t)'0' || data[index] > (uint8_t)'9') {
        return 0;
    }

    limit = negative ? UINT64_C(2147483648) : UINT64_C(2147483647);

    while (index < len &&
           data[index] >= (uint8_t)'0' && data[index] <= (uint8_t)'9') {
        const uint64_t digit = (uint64_t)(data[index] - (uint8_t)'0');

        if (value > (limit - digit) / UINT64_C(10)) {
            return 0;
        }

        value = value * UINT64_C(10) + digit;
        ++index;
    }

    while (index < len && mma_example_is_ascii_space(data[index])) {
        ++index;
    }

    if (index != len) {
        return 0;
    }

    signed_value = negative ? -(int64_t)value : (int64_t)value;
    *output = (int32_t)signed_value;
    return 1;
}

static int mma_example_parse_u32(const uint8_t *data,
                                 size_t len,
                                 uint32_t *output)
{
    size_t index = 0;
    uint64_t value = 0;

    if (data == NULL || output == NULL || len == 0u) {
        return 0;
    }

    if (data[index] == (uint8_t)'+') {
        ++index;
    }

    if (index == len) {
        return 0;
    }

    for (; index < len; ++index) {
        uint64_t digit;

        if (data[index] < (uint8_t)'0' || data[index] > (uint8_t)'9') {
            return 0;
        }

        digit = (uint64_t)(data[index] - (uint8_t)'0');
        if (value > ((uint64_t)UINT32_MAX - digit) / UINT64_C(10)) {
            return 0;
        }

        value = value * UINT64_C(10) + digit;
    }

    *output = (uint32_t)value;
    return 1;
}

/* Returns 1 for a valid option, 0 when absent, and -1 when malformed. */
static int mma_example_get_pow_option(const MMA_RequestInfo *request,
                                      uint32_t *power)
{
    size_t index;

    if (request == NULL || power == NULL ||
        (request->options_count != 0u && request->options == NULL)) {
        return -1;
    }

    for (index = 0; index < request->options_count; ++index) {
        const MMA_OptionInfo *option = &request->options[index];

        if ((option->key_len != 0u && option->key == NULL) ||
            (option->value_len != 0u && option->value == NULL)) {
            return -1;
        }

        if (option->key_len == 3u &&
            memcmp(option->key, "pow", 3u) == 0) {
            return mma_example_parse_u32(
                option->value, option->value_len, power
            ) ? 1 : -1;
        }
    }

    return 0;
}

static int mma_example_checked_mul_i32(int32_t left,
                                       int32_t right,
                                       int32_t *output)
{
    const int64_t product = (int64_t)left * (int64_t)right;

    if (output == NULL ||
        product < (int64_t)INT32_MIN ||
        product > (int64_t)INT32_MAX) {
        return 0;
    }

    *output = (int32_t)product;
    return 1;
}

static int mma_example_checked_pow_i32(int32_t base,
                                       uint32_t exponent,
                                       int32_t *output)
{
    int32_t result = 1;
    int32_t factor = base;

    if (output == NULL) {
        return 0;
    }

    while (exponent != 0u) {
        if ((exponent & 1u) != 0u &&
            !mma_example_checked_mul_i32(result, factor, &result)) {
            return 0;
        }

        exponent >>= 1u;

        if (exponent != 0u &&
            !mma_example_checked_mul_i32(factor, factor, &factor)) {
            return 0;
        }
    }

    *output = result;
    return 1;
}

static void mma_example_echo_route(MMA_CompletionToken *token,
                                   const MMA_RequestInfo *request,
                                   void *user_data)
{
    (void)user_data;

    if (request == NULL) {
        static const uint8_t error[] = "Invalid request";
        (void)mma_example_complete_response(
            token, MMA_RESPONSE_INTERNAL_ERROR, error, sizeof(error) - 1u
        );
        return;
    }

    /*
     * Passing the exact original pointer and length lets the Rust ABI reuse
     * the original Bytes allocation instead of copying the ECHO payload.
     */
    (void)mma_example_complete_response(
        token, MMA_RESPONSE_OK, request->payload, request->payload_len
    );
}

static void mma_example_pow_route(MMA_CompletionToken *token,
                                  const MMA_RequestInfo *request,
                                  void *user_data)
{
    int32_t number = 0;
    int32_t result = 0;
    uint32_t exponent = 2u;
    int option_result;
    char body[128];
    int body_len;

    (void)user_data;

    if (request == NULL) {
        static const uint8_t error[] = "Invalid request";
        (void)mma_example_complete_response(
            token, MMA_RESPONSE_INTERNAL_ERROR, error, sizeof(error) - 1u
        );
        return;
    }

    if (!mma_example_parse_i32(request->payload, request->payload_len, &number)) {
        static const uint8_t error[] = "Invalid payload";
        (void)mma_example_complete_response(
            token, MMA_RESPONSE_BAD_REQUEST, error, sizeof(error) - 1u
        );
        return;
    }

    option_result = mma_example_get_pow_option(request, &exponent);

    /*
     * Match the Rust sample: missing or unparsable "pow" falls back to 2.
     * A structurally invalid option descriptor is treated as malformed too.
     */
    if (option_result <= 0) {
        exponent = 2u;
    }

    if (!mma_example_checked_pow_i32(number, exponent, &result)) {
        static const uint8_t error[] = "Result overflows int32";
        (void)mma_example_complete_response(
            token, MMA_RESPONSE_BAD_REQUEST, error, sizeof(error) - 1u
        );
        return;
    }

    body_len = snprintf(
        body, sizeof(body), "%" PRId32 "^%" PRIu32 " = %" PRId32,
        number, exponent, result
    );

    if (body_len < 0 || (size_t)body_len >= sizeof(body)) {
        static const uint8_t error[] = "Response formatting failed";
        (void)mma_example_complete_response(
            token, MMA_RESPONSE_INTERNAL_ERROR, error, sizeof(error) - 1u
        );
        return;
    }

    (void)mma_example_complete_response(
        token,
        MMA_RESPONSE_OK,
        (const uint8_t *)body,
        (size_t)body_len
    );
}

static void mma_example_send_channel_payload(MMAExampleContext *context,
                                             uint32_t connection_id,
                                             const uint8_t *payload,
                                             size_t payload_len)
{
    MMA_ServerHandle *handle;
    MMA_ResponseInfo response;
    int32_t rc;

    if (context == NULL || (payload == NULL && payload_len != 0u)) {
        return;
    }

    handle = mma_example_get_handle(context);
    if (handle == NULL) {
        /* Server has not published its handle yet, or is shutting down. */
        return;
    }

    memset(&response, 0, sizeof(response));
    response.opcode = MMA_RESPONSE_OK;
    response.payload = payload;
    response.payload_len = payload_len;

    /*
     * conn_id == 0 broadcasts, matching Response::new(0) in the Rust sample.
     * The ABI copies the response buffers before this function returns.
     */
    rc = mma_server_handle_send_to_channel(handle, connection_id, 0u, &response);
    if (rc != MMA_OK) {
        fprintf(stderr, "mma_server_handle_send_to_channel: %d\n", (int)rc);
    }
}

static int mma_example_is_valid_utf8(const uint8_t *data, size_t len)
{
    size_t index = 0;

    if (data == NULL && len != 0u) {
        return 0;
    }

    while (index < len) {
        const uint8_t c = data[index];

        if (c <= 0x7Fu) {
            ++index;
            continue;
        }

        if (c >= 0xC2u && c <= 0xDFu) {
            if (index + 1u >= len ||
                (data[index + 1u] & 0xC0u) != 0x80u) {
                return 0;
            }
            index += 2u;
            continue;
        }

        if (c >= 0xE0u && c <= 0xEFu) {
            uint8_t c1;
            uint8_t c2;

            if (index + 2u >= len) {
                return 0;
            }

            c1 = data[index + 1u];
            c2 = data[index + 2u];

            if ((c2 & 0xC0u) != 0x80u) {
                return 0;
            }

            if (c == 0xE0u) {
                if (c1 < 0xA0u || c1 > 0xBFu) {
                    return 0;
                }
            } else if (c == 0xEDu) {
                if (c1 < 0x80u || c1 > 0x9Fu) {
                    return 0;
                }
            } else if ((c1 & 0xC0u) != 0x80u) {
                return 0;
            }

            index += 3u;
            continue;
        }

        if (c >= 0xF0u && c <= 0xF4u) {
            uint8_t c1;
            uint8_t c2;
            uint8_t c3;

            if (index + 3u >= len) {
                return 0;
            }

            c1 = data[index + 1u];
            c2 = data[index + 2u];
            c3 = data[index + 3u];

            if ((c2 & 0xC0u) != 0x80u ||
                (c3 & 0xC0u) != 0x80u) {
                return 0;
            }

            if (c == 0xF0u) {
                if (c1 < 0x90u || c1 > 0xBFu) {
                    return 0;
                }
            } else if (c == 0xF4u) {
                if (c1 < 0x80u || c1 > 0x8Fu) {
                    return 0;
                }
            } else if ((c1 & 0xC0u) != 0x80u) {
                return 0;
            }

            index += 4u;
            continue;
        }

        return 0;
    }

    return 1;
}

static void mma_example_send_lifecycle_message(MMAExampleContext *context,
                                               const char *event_name,
                                               const uint8_t *payload,
                                               size_t payload_len,
                                               uint32_t connection_id)
{
    static const uint8_t invalid_data[] = "Invalid data";
    static const char middle[] = ": payload: ";
    char suffix[64];
    int suffix_len;
    size_t event_len;
    size_t middle_len;
    size_t suffix_size;
    size_t total_len;
    size_t offset = 0;
    uint8_t *message;

    if (event_name == NULL) {
        return;
    }

    if (!mma_example_is_valid_utf8(payload, payload_len)) {
        payload = invalid_data;
        payload_len = sizeof(invalid_data) - 1u;
    }

    suffix_len = snprintf(
        suffix, sizeof(suffix), ", id: %" PRIu32, connection_id
    );
    if (suffix_len < 0 || (size_t)suffix_len >= sizeof(suffix)) {
        return;
    }

    event_len = strlen(event_name);
    middle_len = sizeof(middle) - 1u;
    suffix_size = (size_t)suffix_len;

    if (event_len > SIZE_MAX - middle_len ||
        event_len + middle_len > SIZE_MAX - payload_len ||
        event_len + middle_len + payload_len > SIZE_MAX - suffix_size) {
        fprintf(stderr, "lifecycle message is too large\n");
        return;
    }

    total_len = event_len + middle_len + payload_len + suffix_size;
    message = (uint8_t *)malloc(total_len == 0u ? 1u : total_len);
    if (message == NULL) {
        fprintf(stderr, "lifecycle message allocation failed\n");
        return;
    }

    memcpy(message + offset, event_name, event_len);
    offset += event_len;

    memcpy(message + offset, middle, middle_len);
    offset += middle_len;

    if (payload_len != 0u) {
        memcpy(message + offset, payload, payload_len);
        offset += payload_len;
    }

    memcpy(message + offset, suffix, suffix_size);
    offset += suffix_size;

    mma_example_send_channel_payload(context, 0u, message, offset);
    free(message);
}

static void mma_example_send_channel(const MMA_RequestInfo *request,
                                     uint32_t connection_id,
                                     void *user_data)
{
    MMAExampleContext *context = (MMAExampleContext *)user_data;

    (void)connection_id; /* The Rust sample broadcasts to channel 0. */

    if (request != NULL) {
        mma_example_send_channel_payload(
            context, 0u, request->payload, request->payload_len
        );
    }
}

static void mma_example_channel_connected(const MMA_RequestInfo *request,
                                          uint32_t connection_id,
                                          void *user_data)
{
    if (request == NULL) {
        return;
    }

    mma_example_send_lifecycle_message(
        (MMAExampleContext *)user_data,
        "Connect",
        request->payload,
        request->payload_len,
        connection_id
    );
}

static void mma_example_channel_disconnected(const MMA_RequestInfo *request,
                                             uint32_t connection_id,
                                             void *user_data)
{
    if (request == NULL) {
        return;
    }

    mma_example_send_lifecycle_message(
        (MMAExampleContext *)user_data,
        "Disconnect",
        request->payload,
        request->payload_len,
        connection_id
    );
}

static void mma_example_change_route(MMA_CompletionToken *token,
                                     const MMA_RequestInfo *request,
                                     void *user_data)
{
    MMAExampleContext *context = (MMAExampleContext *)user_data;
    MMA_ServerHandle *handle;
    MMA_ServerConfig changed_config;
    int32_t rc;

    if (context == NULL || request == NULL) {
        static const uint8_t error[] = "Invalid request context";
        (void)mma_example_complete_response(
            token, MMA_RESPONSE_INTERNAL_ERROR, error, sizeof(error) - 1u
        );
        return;
    }

    handle = mma_example_get_handle(context);
    if (handle == NULL) {
        static const uint8_t error[] = "Server handle is not ready";
        (void)mma_example_complete_response(
            token, MMA_RESPONSE_INTERNAL_ERROR, error, sizeof(error) - 1u
        );
        return;
    }

    /*
     * Preserve address, limits, timeouts and TLS exactly. Only the Framer
     * settings are changed; the Rust ServerHandle rejects immutable changes.
     */
    if (!mma_example_fill_config(
            &changed_config, context->port, context->tls_config, 1)) {
        static const uint8_t error[] = "Failed to construct config";
        (void)mma_example_complete_response(
            token, MMA_RESPONSE_INTERNAL_ERROR, error, sizeof(error) - 1u
        );
        return;
    }

    rc = mma_server_handle_change_config(handle, &changed_config);
    if (rc != MMA_OK) {
        fprintf(stderr, "mma_server_handle_change_config: %d\n", (int)rc);
        static const uint8_t error[] = "Configuration change failed";
        (void)mma_example_complete_response(
            token, MMA_RESPONSE_INTERNAL_ERROR, error, sizeof(error) - 1u
        );
        return;
    }

    (void)mma_example_complete_response(token, MMA_RESPONSE_OK, NULL, 0u);
}

static int mma_example_register_route(MMA_Server *server,
                                      const char *route,
                                      MMA_RouteCallback callback,
                                      void *user_data)
{
    const int32_t rc = mma_server_register_route(
        server,
        (const uint8_t *)route,
        strlen(route),
        callback,
        user_data
    );

    if (rc != MMA_OK) {
        fprintf(stderr, "register route %s: %d\n", route, (int)rc);
        return 0;
    }

    return 1;
}

static int mma_example_run_server(uint16_t port,
                                  const MMA_TLSConfig *tls_config)
{
    MMA_ServerConfig config;
    MMA_Server *server = NULL;
    MMA_ServerHandle *handle = NULL;
    MMAExampleContext context;
    int32_t rc;
    int started = 0;
    int exit_code = 1;
    uint16_t actual_port = port;

#ifdef _WIN32
    context.handle = NULL;
#else
    atomic_init(&context.handle, NULL);
#endif
    context.port = port;
    context.tls_config = tls_config;

    if (mma_abi_version() != MMA_ABI_VERSION) {
        fprintf(stderr,
                "MMA ABI mismatch: header expects %u, library reports %u\n",
                (unsigned)MMA_ABI_VERSION,
                (unsigned)mma_abi_version());
        return 1;
    }

    if (!mma_example_fill_config(&config, port, tls_config, 0)) {
        return 1;
    }

    rc = mma_server_create(&config, &server);
    if (rc != MMA_OK || server == NULL) {
        fprintf(stderr, "mma_server_create: %d\n", (int)rc);
        return 1;
    }

    if (!mma_example_register_route(
            server, "POW", mma_example_pow_route, NULL) ||
        !mma_example_register_route(
            server, "ECHO", mma_example_echo_route, NULL) ||
        !mma_example_register_route(
            server, "CHANGE", mma_example_change_route, &context)) {
        goto cleanup;
    }

    rc = mma_server_register_channel_handler(
        server,
        (const uint8_t *)"SEND",
        sizeof("SEND") - 1u,
        mma_example_send_channel,
        &context
    );
    if (rc != MMA_OK) {
        fprintf(stderr, "register channel handler SEND: %d\n", (int)rc);
        goto cleanup;
    }

    rc = mma_server_register_on_channel_connect_handler(
        server, mma_example_channel_connected, &context
    );
    if (rc != MMA_OK) {
        fprintf(stderr, "register connect handler: %d\n", (int)rc);
        goto cleanup;
    }

    rc = mma_server_register_on_channel_disconnect_handler(
        server, mma_example_channel_disconnected, &context
    );
    if (rc != MMA_OK) {
        fprintf(stderr, "register disconnect handler: %d\n", (int)rc);
        goto cleanup;
    }

    rc = mma_server_start(server);
    if (rc != MMA_OK) {
        fprintf(stderr, "mma_server_start: %d\n", (int)rc);
        goto cleanup;
    }
    started = 1;

    rc = mma_server_get_handle(server, &handle);
    if (rc != MMA_OK || handle == NULL) {
        fprintf(stderr, "mma_server_get_handle: %d\n", (int)rc);
        goto cleanup;
    }

    /*
     * Publish after get_handle. Atomic/Interlocked access prevents a race if
     * a client reaches a callback immediately after the listener starts.
     */
    mma_example_set_handle(&context, handle);

    rc = mma_server_local_port(server, &actual_port);
    if (rc != MMA_OK) {
        fprintf(stderr, "mma_server_local_port: %d\n", (int)rc);
        goto cleanup;
    }

    mma_example_reset_stop_requested();
    if (!mma_example_install_shutdown_handlers()) {
        goto cleanup;
    }

    printf("MMA server listening on 0.0.0.0:%u\n", (unsigned)actual_port);
    printf("Routes: POW, ECHO, CHANGE; channel handler: SEND\n");
    printf("TLS: %s\n", tls_config != NULL ? "enabled" : "disabled");
    printf("Press Ctrl+C to stop.\n");
    fflush(stdout);

    while (!mma_example_should_stop()) {
#ifdef _WIN32
        Sleep(100);
#else
        (void)sleep(1);
#endif
    }

    exit_code = 0;

cleanup:
    mma_example_remove_shutdown_handlers();

    if (started) {
        rc = mma_server_stop(server);
        if (rc != MMA_OK) {
            fprintf(stderr, "mma_server_stop: %d\n", (int)rc);
            exit_code = 1;
        }
    }

    /* stop() joins the callback/runtime thread before context/handle teardown. */
    mma_example_set_handle(&context, NULL);

    if (handle != NULL) {
        mma_server_handle_destroy(handle);
    }

    mma_server_destroy(server);
    return exit_code;
}

static int mma_example_parse_port(const char *text, uint16_t *port_out)
{
    unsigned long value;
    char *end = NULL;

    if (text == NULL || port_out == NULL || *text == '\0') {
        return 0;
    }

    errno = 0;
    value = strtoul(text, &end, 10);

    if (errno != 0 || end == text || *end != '\0' ||
        value == 0ul || value > (unsigned long)UINT16_MAX) {
        return 0;
    }

    *port_out = (uint16_t)value;
    return 1;
}


/*
 * Standalone TLS server example for MMA C ABI 3.
 *
 * Usage:
 *   example_with_tls.exe <certificate.pem> <private-key.pem> [port]
 *
 * Routes:
 *   POW     - computes an int32 power; optional textual option "pow"
 *   ECHO    - returns the request payload without copying it in the ABI
 *   CHANGE  - switches to the alternate Framer layout
 *
 * Channel handler:
 *   SEND    - broadcasts the received payload to channel 0
 *
 * TLS is configured before mma_server_create(). The CHANGE route preserves
 * the TLS configuration and all other runtime-immutable server settings.
 */
int main(int argc, char **argv)
{
    uint16_t port = (uint16_t)MMA_EXAMPLE_DEFAULT_PORT;
    MMA_TLSConfig tls_config;

    if (argc < 3 || argc > 4) {
        fprintf(stderr,
                "Usage: %s <certificate.pem> <private-key.pem> [port]\n",
                argv[0]);
        return 2;
    }

    if (argc == 4 && !mma_example_parse_port(argv[3], &port)) {
        fprintf(stderr, "Invalid port: %s\n", argv[3]);
        return 2;
    }

    tls_config.tls_certificate_path = argv[1];
    tls_config.tls_key_path = argv[2];
    tls_config.tls_handshake_timeout = MMA_EXAMPLE_TLS_HANDSHAKE_TIMEOUT_MS;

    return mma_example_run_server(port, &tls_config);
}
