/*
 * Minimal MMA TCP server example for C ABI 4.
 *
 * Routes:
 *   ECHO - returns the request payload unchanged.
 *   POW  - parses an int32 payload and computes payload ^ option("pow").
 *          The "pow" option is optional; its default is 2.
 *
 * Route callback data and MMA_CompletionToken are callback-scoped.
 * mma_request_complete() consumes the response descriptor synchronously.
 */

#include "mma.h"

#include <errno.h>
#include <inttypes.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int complete_response(
    MMA_CompletionToken *token,
    const MMA_RequestInfo *request,
    uint8_t opcode,
    const uint8_t *payload,
    uint32_t payload_len
) {
    MMA_ResponseInfo response = {0};

    if (token == NULL || request == NULL ||
        (payload == NULL && payload_len != 0u) ||
        (request->route == NULL && request->route_len != 0u)) {
        return MMA_INVALID_ARGUMENT;
    }

    /*
     * In ABI 4, responses carry the request route. Omitting this field makes
     * the response route empty; it is not inferred by the Rust implementation.
     */
    response.route = request->route;
    response.route_len = request->route_len;
    response.opcode = opcode;
    response.payload = payload;
    response.payload_len = payload_len;

    return mma_request_complete(token, &response);
}

static void respond_error(
    MMA_CompletionToken *token,
    const MMA_RequestInfo *request,
    uint8_t opcode,
    const char *message
) {
    const int32_t rc = complete_response(
        token,
        request,
        opcode,
        (const uint8_t *)message,
        (uint32_t)strlen(message)
    );

    if (rc != MMA_OK) {
        fprintf(stderr, "mma_request_complete failed: %d\n", (int)rc);
    }
}

static int parse_i32(const uint8_t *data, uint32_t length, int32_t *output) {
    uint32_t i = 0;
    int negative = 0;
    uint64_t value = 0;
    uint64_t limit;

    if (data == NULL || output == NULL || length == 0u) {
        return 0;
    }

    if (data[i] == (uint8_t)'+' || data[i] == (uint8_t)'-') {
        negative = data[i] == (uint8_t)'-';
        ++i;
    }

    if (i == length) {
        return 0;
    }

    limit = negative ? UINT64_C(2147483648) : UINT64_C(2147483647);

    for (; i < length; ++i) {
        uint64_t digit;

        if (data[i] < (uint8_t)'0' || data[i] > (uint8_t)'9') {
            return 0;
        }

        digit = (uint64_t)(data[i] - (uint8_t)'0');
        if (value > (limit - digit) / UINT64_C(10)) {
            return 0;
        }

        value = value * UINT64_C(10) + digit;
    }

    *output = negative ? (int32_t)(-(int64_t)value) : (int32_t)value;
    return 1;
}

static int parse_u32(const uint8_t *data, uint16_t length, uint32_t *output) {
    uint16_t i = 0;
    uint64_t value = 0;

    if (data == NULL || output == NULL || length == 0u) {
        return 0;
    }

    if (data[i] == (uint8_t)'+') {
        ++i;
    }

    if (i == length) {
        return 0;
    }

    for (; i < length; ++i) {
        uint64_t digit;

        if (data[i] < (uint8_t)'0' || data[i] > (uint8_t)'9') {
            return 0;
        }

        digit = (uint64_t)(data[i] - (uint8_t)'0');
        if (value > ((uint64_t)UINT32_MAX - digit) / UINT64_C(10)) {
            return 0;
        }

        value = value * UINT64_C(10) + digit;
    }

    *output = (uint32_t)value;
    return 1;
}

/* Returns 1 if found, 0 if absent, and -1 if the option is malformed. */
static int get_power_option(
    const MMA_RequestInfo *request,
    uint32_t *power
) {
    uint8_t i;

    if (request == NULL || power == NULL ||
        (request->options_count != 0u && request->options == NULL)) {
        return -1;
    }

    for (i = 0; i < request->options_count; ++i) {
        const MMA_OptionInfo *option = &request->options[i];

        if ((option->key_len != 0u && option->key == NULL) ||
            (option->value_len != 0u && option->value == NULL)) {
            return -1;
        }

        if (option->key_len == 3u &&
            memcmp(option->key, "pow", 3u) == 0) {
            return parse_u32(option->value, option->value_len, power) ? 1 : -1;
        }
    }

    return 0;
}

static int checked_mul_i32(int32_t left, int32_t right, int32_t *output) {
    const int64_t product = (int64_t)left * (int64_t)right;

    if (output == NULL ||
        product < (int64_t)INT32_MIN ||
        product > (int64_t)INT32_MAX) {
        return 0;
    }

    *output = (int32_t)product;
    return 1;
}

static int checked_pow_i32(int32_t base, uint32_t exponent, int32_t *output) {
    int32_t result = 1;
    int32_t factor = base;

    if (output == NULL) {
        return 0;
    }

    while (exponent != 0u) {
        if ((exponent & 1u) != 0u &&
            !checked_mul_i32(result, factor, &result)) {
            return 0;
        }

        exponent >>= 1u;

        if (exponent != 0u &&
            !checked_mul_i32(factor, factor, &factor)) {
            return 0;
        }
    }

    *output = result;
    return 1;
}

static void echo_route(
    MMA_CompletionToken *token,
    const MMA_RequestInfo *request,
    void *user_data
) {
    const int32_t rc = complete_response(
        token,
        request,
        MMA_RESPONSE_OK,
        request != NULL ? request->payload : NULL,
        request != NULL ? request->payload_len : 0u
    );

    (void)user_data;

    if (rc != MMA_OK) {
        fprintf(stderr, "ECHO completion failed: %d\n", (int)rc);
    }
}

static void pow_route(
    MMA_CompletionToken *token,
    const MMA_RequestInfo *request,
    void *user_data
) {
    int32_t number;
    int32_t result;
    uint32_t exponent = 2u;
    int option_status;
    char output[96];
    int output_length;
    int32_t rc;

    (void)user_data;

    if (request == NULL ||
        !parse_i32(request->payload, request->payload_len, &number)) {
        respond_error(
            token, request, MMA_RESPONSE_BAD_REQUEST, "Invalid int32 payload"
        );
        return;
    }

    option_status = get_power_option(request, &exponent);
    if (option_status < 0) {
        respond_error(
            token, request, MMA_RESPONSE_BAD_REQUEST, "Invalid pow option"
        );
        return;
    }

    if (option_status == 0) {
        exponent = 2u;
    }

    if (!checked_pow_i32(number, exponent, &result)) {
        respond_error(
            token, request, MMA_RESPONSE_BAD_REQUEST, "int32 result overflow"
        );
        return;
    }

    output_length = snprintf(
        output,
        sizeof(output),
        "%" PRId32 "^%" PRIu32 " = %" PRId32,
        number,
        exponent,
        result
    );

    if (output_length < 0 || (size_t)output_length >= sizeof(output)) {
        respond_error(
            token, request, MMA_RESPONSE_INTERNAL_ERROR, "Formatting failed"
        );
        return;
    }

    rc = complete_response(
        token,
        request,
        MMA_RESPONSE_OK,
        (const uint8_t *)output,
        (uint32_t)output_length
    );

    if (rc != MMA_OK) {
        fprintf(stderr, "POW completion failed: %d\n", (int)rc);
    }
}

static int parse_port(const char *text, uint16_t *port) {
    unsigned long value;
    char *end = NULL;

    if (text == NULL || port == NULL || *text == '\0') {
        return 0;
    }

    errno = 0;
    value = strtoul(text, &end, 10);

    if (errno != 0 || end == text || *end != '\0' ||
        value == 0ul || value > (unsigned long)UINT16_MAX) {
        return 0;
    }

    *port = (uint16_t)value;
    return 1;
}

static int run_server(const MMA_TLSConfig *tls_config, uint16_t port) {
    MMA_ServerConfig config;
    MMA_Server *server = NULL;
    uint16_t actual_port = port;
    int32_t rc;
    int started = 0;
    int exit_code = 1;

    if (mma_abi_version() != MMA_ABI_VERSION) {
        fprintf(
            stderr,
            "MMA ABI mismatch: header=%u library=%u\n",
            (unsigned)MMA_ABI_VERSION,
            (unsigned)mma_abi_version()
        );
        return 1;
    }

    rc = mma_server_config_default(&config);
    if (rc != MMA_OK) {
        fprintf(stderr, "mma_server_config_default failed: %d\n", (int)rc);
        return 1;
    }

    config.bind_ip = "0.0.0.0";
    config.port = port;
    config.tls_config = tls_config;
    config.logging_config.enabled = 0u;

    rc = mma_server_create(&config, &server);
    if (rc != MMA_OK || server == NULL) {
        fprintf(stderr, "mma_server_create failed: %d\n", (int)rc);
        return 1;
    }

    rc = mma_server_register_route(
        server,
        (const uint8_t *)"ECHO",
        sizeof("ECHO") - 1u,
        echo_route,
        NULL
    );
    if (rc != MMA_OK) {
        fprintf(stderr, "Register ECHO failed: %d\n", (int)rc);
        goto cleanup;
    }

    rc = mma_server_register_route(
        server,
        (const uint8_t *)"POW",
        sizeof("POW") - 1u,
        pow_route,
        NULL
    );
    if (rc != MMA_OK) {
        fprintf(stderr, "Register POW failed: %d\n", (int)rc);
        goto cleanup;
    }

    rc = mma_server_start(server);
    if (rc != MMA_OK) {
        fprintf(stderr, "mma_server_start failed: %d\n", (int)rc);
        goto cleanup;
    }
    started = 1;

    rc = mma_server_local_port(server, &actual_port);
    if (rc != MMA_OK) {
        fprintf(stderr, "mma_server_local_port failed: %d\n", (int)rc);
        goto cleanup;
    }

    printf(
        "MMA ABI %u server listening on 0.0.0.0:%u (%s)\n",
        (unsigned)MMA_ABI_VERSION,
        (unsigned)actual_port,
        tls_config != NULL ? "TLS" : "plain TCP"
    );
    printf("Routes: ECHO, POW. Press Enter to stop.\n");
    (void)fflush(stdout);
    (void)getchar();

    exit_code = 0;

cleanup:
    if (started) {
        rc = mma_server_stop(server);
        if (rc != MMA_OK) {
            fprintf(stderr, "mma_server_stop failed: %d\n", (int)rc);
            exit_code = 1;
        }
    }

    mma_server_destroy(server);
    return exit_code;
}

int main(int argc, char **argv) {
    uint16_t port = 8080u;
    MMA_TLSConfig tls_config;

    if (argc < 3 || argc > 4) {
        fprintf(
            stderr,
            "Usage: %s <certificate.pem> <private-key.pem> [port]\n",
            argv[0]
        );
        return 2;
    }

    if (argc == 4 && !parse_port(argv[3], &port)) {
        fprintf(stderr, "Invalid port: %s\n", argv[3]);
        return 2;
    }

    tls_config.tls_certificate_path = argv[1];
    tls_config.tls_key_path = argv[2];
    tls_config.tls_handshake_timeout = UINT64_C(10000);

    return run_server(&tls_config, port);
}
