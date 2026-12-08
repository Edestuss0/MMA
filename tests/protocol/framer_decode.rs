use std::sync::Arc;

use arc_swap::ArcSwap;
use bytes::{Bytes, BytesMut};
use tokio_util::codec::Decoder;

use MMA::{
    config::config::{BigBytesConfig, BodyOrder, FramerConfig, MMA_VERSION, RESERVED_SUFFIX},
    core::commands::{ProtocolError, Request, RequestHeaders, RequestOpcode},
    protocol::framer::Framer,
};

fn all_body_orders() -> [BodyOrder; 6] {
    [
        BodyOrder::RouteOptionsPayload,
        BodyOrder::RoutePayloadOptions,
        BodyOrder::OptionsRoutePayload,
        BodyOrder::OptionsPayloadRoute,
        BodyOrder::PayloadRouteOptions,
        BodyOrder::PayloadOptionsRoute,
    ]
}

fn all_big_bytes_orders() -> [[u8; 3]; 6] {
    [
        [1, 2, 3],
        [1, 3, 2],
        [2, 1, 3],
        [2, 3, 1],
        [3, 1, 2],
        [3, 2, 1],
    ]
}

fn new_framer(config: &FramerConfig) -> Framer {
    Framer::new(Arc::new(ArcSwap::from_pointee(config.clone())))
        .expect("test FramerConfig must be valid")
}

fn sample_request() -> Request {
    let route = Bytes::from_static(b"/v1/messages/send");
    let payload = Bytes::from_static(b"payload\0with\xffbinary-data");
    let options = vec![
        (
            Bytes::from_static(b"content-type"),
            Bytes::from_static(b"application/octet-stream"),
        ),
        (
            Bytes::from_static(b"encoding"),
            Bytes::from_static(b"binary"),
        ),
        (Bytes::from_static(b"sequence"), Bytes::from_static(b"42")),
    ];
    let options_len = encoded_options(&options, true).len();

    Request {
        headers: RequestHeaders {
            opcode: RequestOpcode::Once,
            version: MMA_VERSION,
            payload_len: payload.len() as u32,
            route_len: route.len() as u8,
            options_len: options_len as u32,
            options_count: options.len() as u8,
            req_id: 0x1234_5678,
        },
        payload,
        route,
        options,
    }
}

fn encoded_options(options: &[(Bytes, Bytes)], key_first: bool) -> Vec<u8> {
    let mut encoded = Vec::new();

    for (key, value) in options {
        encoded.extend_from_slice(&(key.len() as u16).to_be_bytes());
        encoded.extend_from_slice(&(value.len() as u16).to_be_bytes());

        if key_first {
            encoded.extend_from_slice(key);
            encoded.extend_from_slice(value);
        } else {
            encoded.extend_from_slice(value);
            encoded.extend_from_slice(key);
        }
    }

    encoded
}

/// Builds a request frame independently of the production Encoder.
/// This prevents matching Encoder/Decoder mistakes from making round-trip tests pass.
fn encode_request_frame(config: &FramerConfig, request: &Request) -> BytesMut {
    let header_len = config.header_length as usize;
    let suffix_len = RESERVED_SUFFIX as usize;
    assert!(header_len >= suffix_len);

    let options = encoded_options(&request.options, config.options_key_first);
    let route_len = request.route.len();
    let payload_len = request.payload.len();

    assert!(route_len <= u8::MAX as usize);
    assert!(options.len() <= u32::MAX as usize);
    assert!(payload_len <= u32::MAX as usize);
    assert!(request.options.len() <= u8::MAX as usize);

    let mut frame = BytesMut::with_capacity(header_len + route_len + options.len() + payload_len);
    frame.resize(header_len, 0);

    frame[(config.opcode_pos - 1) as usize] = request.headers.opcode as u8;
    frame[(config.version_pos - 1) as usize] = request.headers.version;
    frame[(config.route_len_pos - 1) as usize] = route_len as u8;
    frame[(config.options_count_pos - 1) as usize] = request.headers.options_count;

    let mut big_bytes = [0_u8; 12];
    let mut values = [0_u32; 3];
    values[(config.big_bytes_config.options_len_order - 1) as usize] = options.len() as u32;
    values[(config.big_bytes_config.payload_len_order - 1) as usize] = payload_len as u32;
    values[(config.big_bytes_config.req_id_order - 1) as usize] = request.headers.req_id;

    for (slot, value) in big_bytes.chunks_exact_mut(4).zip(values) {
        slot.copy_from_slice(&value.to_be_bytes());
    }

    let suffix_start = header_len - suffix_len;
    frame[suffix_start..header_len].copy_from_slice(&big_bytes);

    match &config.body_order {
        BodyOrder::RouteOptionsPayload => {
            frame.extend_from_slice(&request.route);
            frame.extend_from_slice(&options);
            frame.extend_from_slice(&request.payload);
        }
        BodyOrder::RoutePayloadOptions => {
            frame.extend_from_slice(&request.route);
            frame.extend_from_slice(&request.payload);
            frame.extend_from_slice(&options);
        }
        BodyOrder::OptionsRoutePayload => {
            frame.extend_from_slice(&options);
            frame.extend_from_slice(&request.route);
            frame.extend_from_slice(&request.payload);
        }
        BodyOrder::OptionsPayloadRoute => {
            frame.extend_from_slice(&options);
            frame.extend_from_slice(&request.payload);
            frame.extend_from_slice(&request.route);
        }
        BodyOrder::PayloadRouteOptions => {
            frame.extend_from_slice(&request.payload);
            frame.extend_from_slice(&request.route);
            frame.extend_from_slice(&options);
        }
        BodyOrder::PayloadOptionsRoute => {
            frame.extend_from_slice(&request.payload);
            frame.extend_from_slice(&options);
            frame.extend_from_slice(&request.route);
        }
    }

    frame
}

#[test]
fn decoder_decodes_default_frame_with_options_and_binary_payload() {
    let config = FramerConfig::default();
    let expected = sample_request();
    let mut src = encode_request_frame(&config, &expected);
    let mut framer = new_framer(&config);

    let actual = framer
        .decode(&mut src)
        .expect("decoding must succeed")
        .expect("complete frame must produce a request");

    assert_eq!(actual, expected);
    assert!(src.is_empty(), "decoder must consume exactly one frame");
}

#[test]
fn decoder_supports_all_body_orders_big_bytes_orders_and_option_layouts() {
    for body_order in all_body_orders() {
        for big_bytes_order in all_big_bytes_orders() {
            for options_key_first in [true, false] {
                let mut config = FramerConfig::default();
                config.body_order = body_order.clone();
                config.big_bytes_config = BigBytesConfig {
                    options_len_order: big_bytes_order[0],
                    payload_len_order: big_bytes_order[1],
                    req_id_order: big_bytes_order[2],
                };
                config.options_key_first = options_key_first;

                let expected = sample_request();
                let mut src = encode_request_frame(&config, &expected);
                let mut framer = new_framer(&config);

                let actual = framer
                    .decode(&mut src)
                    .unwrap_or_else(|error| {
                        panic!(
                            "decoding failed for body order {body_order:?}, BigBytes order \
                             {big_bytes_order:?}, options_key_first={options_key_first}: {error}"
                        )
                    })
                    .expect("complete frame must produce a request");

                assert_eq!(actual, expected);
                assert!(src.is_empty());
            }
        }
    }
}

#[test]
fn decoder_returns_none_for_empty_input() {
    let config = FramerConfig::default();
    let mut framer = new_framer(&config);
    let mut src = BytesMut::new();

    assert!(framer.decode(&mut src).unwrap().is_none());
    assert!(src.is_empty());
}

#[test]
fn decoder_waits_for_partial_header_and_partial_body() {
    let config = FramerConfig::default();
    let expected = sample_request();
    let frame = encode_request_frame(&config, &expected);
    let header_len = config.header_length as usize;

    let mut framer = new_framer(&config);
    let mut src = BytesMut::from(&frame[..header_len - 1]);

    assert!(framer.decode(&mut src).unwrap().is_none());
    assert_eq!(src.as_ref(), &frame[..header_len - 1]);

    src.extend_from_slice(&frame[header_len - 1..header_len + 1]);
    assert!(framer.decode(&mut src).unwrap().is_none());
    assert_eq!(src.as_ref(), &frame[..header_len + 1]);

    src.extend_from_slice(&frame[header_len + 1..]);
    let actual = framer
        .decode(&mut src)
        .unwrap()
        .expect("completed frame must be decoded");

    assert_eq!(actual, expected);
    assert!(src.is_empty());
}

#[test]
fn decoder_reads_multiple_frames_from_one_buffer() {
    let config = FramerConfig::default();
    let first = sample_request();

    let mut second = sample_request();
    second.headers.req_id = 0x8765_4321;
    second.route = Bytes::from_static(b"/v1/health");
    second.payload = Bytes::from_static(b"ok");
    second.options.clear();
    second.headers.route_len = second.route.len() as u8;
    second.headers.payload_len = second.payload.len() as u32;
    second.headers.options_len = 0;
    second.headers.options_count = 0;

    let mut src = encode_request_frame(&config, &first);
    src.extend_from_slice(&encode_request_frame(&config, &second));

    let mut framer = new_framer(&config);

    let actual_first = framer.decode(&mut src).unwrap().unwrap();
    let actual_second = framer.decode(&mut src).unwrap().unwrap();

    assert_eq!(actual_first, first);
    assert_eq!(actual_second, second);
    assert!(src.is_empty());
}

#[test]
fn decoder_preserves_version_field() {
    let config = FramerConfig::default();
    let mut expected = sample_request();
    expected.headers.version = 0x7f;

    let mut src = encode_request_frame(&config, &expected);
    let mut framer = new_framer(&config);
    let actual = framer.decode(&mut src).unwrap().unwrap();

    assert_eq!(actual.headers.version, 0x7f);
    assert_eq!(actual, expected);
}

#[test]
fn decoder_rejects_options_count_that_does_not_match_option_data() {
    let config = FramerConfig::default();
    let mut malformed = sample_request();
    malformed.options.clear();
    malformed.headers.options_count = 1;
    malformed.headers.options_len = 0;

    let mut src = encode_request_frame(&config, &malformed);
    let mut framer = new_framer(&config);

    assert!(matches!(
        framer.decode(&mut src),
        Err(ProtocolError::InvalidFrame { .. })
    ));
}
