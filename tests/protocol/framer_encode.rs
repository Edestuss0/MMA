use std::sync::Arc;

use arc_swap::ArcSwap;
use bytes::{Bytes, BytesMut};
use tokio_util::codec::Encoder;

use MMA::{
    config::config::{BigBytesConfig, BodyOrder, FramerConfig, RESERVED_SUFFIX},
    core::commands::{ProtocolError, Response, ResponseOpcode},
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

fn sample_response() -> Response {
    let mut response = Response::new(0x1234_5678, Bytes::from_static(b"/v1/messages/send"));

    response.headers.opcode = ResponseOpcode::ChannelMessage;
    response.payload = Bytes::from_static(b"payload\0with\xffbinary-data");
    response.options = vec![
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

    response
}

fn expected_options_bytes(options: &[(Bytes, Bytes)], key_first: bool) -> Vec<u8> {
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

fn read_big_bytes(frame: &[u8], config: &FramerConfig) -> (u32, u32, u32) {
    let header_len = config.header_length as usize;
    let suffix_len = RESERVED_SUFFIX as usize;
    let suffix_start = header_len - suffix_len;
    let suffix = &frame[suffix_start..header_len];

    let mut slots = [0_u32; 3];
    for (index, chunk) in suffix.chunks_exact(4).enumerate() {
        slots[index] = u32::from_be_bytes(
            chunk
                .try_into()
                .expect("each BigBytes field must contain four bytes"),
        );
    }

    let options_len = slots[(config.big_bytes_config.options_len_order - 1) as usize];
    let payload_len = slots[(config.big_bytes_config.payload_len_order - 1) as usize];
    let req_id = slots[(config.big_bytes_config.req_id_order - 1) as usize];

    (options_len, payload_len, req_id)
}

fn take_part<'a>(frame: &'a [u8], offset: &mut usize, len: usize) -> &'a [u8] {
    let end = (*offset)
        .checked_add(len)
        .expect("test frame offset must not overflow");
    let part = &frame[*offset..end];
    *offset = end;
    part
}

/// Verifies the wire representation directly, without using the production Decoder.
fn assert_encoded_response(frame: &[u8], config: &FramerConfig, response: &Response) {
    let header_len = config.header_length as usize;
    assert!(
        frame.len() >= header_len,
        "encoded frame is shorter than its header"
    );

    let header = &frame[..header_len];

    assert_eq!(
        header[(config.opcode_pos - 1) as usize],
        response.headers.opcode as u8,
        "incorrect opcode field",
    );
    assert_eq!(
        header[(config.version_pos - 1) as usize],
        response.headers.version,
        "incorrect version field",
    );
    assert_eq!(
        header[(config.route_len_pos - 1) as usize] as usize,
        response.route.len(),
        "incorrect route length field",
    );
    assert_eq!(
        header[(config.options_count_pos - 1) as usize] as usize,
        response.options.len(),
        "incorrect options count field",
    );

    let (options_len, payload_len, req_id) = read_big_bytes(frame, config);
    let expected_options = expected_options_bytes(&response.options, config.options_key_first);

    assert_eq!(
        options_len as usize,
        expected_options.len(),
        "incorrect options length"
    );
    assert_eq!(
        payload_len as usize,
        response.payload.len(),
        "incorrect payload length"
    );
    assert_eq!(req_id, response.headers.req_id, "incorrect request ID");

    let expected_frame_len =
        header_len + response.route.len() + expected_options.len() + response.payload.len();
    assert_eq!(
        frame.len(),
        expected_frame_len,
        "frame contains missing or trailing bytes",
    );

    let mut offset = header_len;
    let (route, options, payload) = match &config.body_order {
        BodyOrder::RouteOptionsPayload => (
            take_part(frame, &mut offset, response.route.len()),
            take_part(frame, &mut offset, options_len as usize),
            take_part(frame, &mut offset, payload_len as usize),
        ),
        BodyOrder::RoutePayloadOptions => {
            let route = take_part(frame, &mut offset, response.route.len());
            let payload = take_part(frame, &mut offset, payload_len as usize);
            let options = take_part(frame, &mut offset, options_len as usize);
            (route, options, payload)
        }
        BodyOrder::OptionsRoutePayload => {
            let options = take_part(frame, &mut offset, options_len as usize);
            let route = take_part(frame, &mut offset, response.route.len());
            let payload = take_part(frame, &mut offset, payload_len as usize);
            (route, options, payload)
        }
        BodyOrder::OptionsPayloadRoute => {
            let options = take_part(frame, &mut offset, options_len as usize);
            let payload = take_part(frame, &mut offset, payload_len as usize);
            let route = take_part(frame, &mut offset, response.route.len());
            (route, options, payload)
        }
        BodyOrder::PayloadRouteOptions => {
            let payload = take_part(frame, &mut offset, payload_len as usize);
            let route = take_part(frame, &mut offset, response.route.len());
            let options = take_part(frame, &mut offset, options_len as usize);
            (route, options, payload)
        }
        BodyOrder::PayloadOptionsRoute => {
            let payload = take_part(frame, &mut offset, payload_len as usize);
            let options = take_part(frame, &mut offset, options_len as usize);
            let route = take_part(frame, &mut offset, response.route.len());
            (route, options, payload)
        }
    };

    assert_eq!(
        offset,
        frame.len(),
        "body parser did not consume the complete frame"
    );
    assert_eq!(route, response.route.as_ref());
    assert_eq!(options, expected_options.as_slice());
    assert_eq!(payload, response.payload.as_ref());
}

#[test]
fn encoding_payload_and_route_without_options_default_config() {
    let config = FramerConfig::default();
    let mut response = Response::new(13, Bytes::from_static(b"ECHO"));
    response.payload = Bytes::from_static(b"IHATETHISPROJECT");

    let mut framer = new_framer(&config);
    let mut dst = BytesMut::new();

    framer
        .encode(response.clone(), &mut dst)
        .expect("encoding response must succeed");

    assert_encoded_response(&dst, &config, &response);
}

#[test]
fn encoding_payload_route_and_options_default_config() {
    let config = FramerConfig::default();
    let response = sample_response();

    let mut framer = new_framer(&config);
    let mut dst = BytesMut::new();

    framer
        .encode(response.clone(), &mut dst)
        .expect("encoding response must succeed");

    assert_encoded_response(&dst, &config, &response);
}

#[test]
fn encoding_supports_all_body_orders_big_bytes_orders_and_option_layouts() {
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

                let response = sample_response();
                let mut framer = new_framer(&config);
                let mut dst = BytesMut::new();

                framer
                    .encode(response.clone(), &mut dst)
                    .unwrap_or_else(|error| {
                        panic!(
                            "encoding failed for body order {body_order:?}, BigBytes order \
                             {big_bytes_order:?}, options_key_first={options_key_first}: {error}"
                        )
                    });

                assert_encoded_response(&dst, &config, &response);
            }
        }
    }
}

#[test]
fn encoder_appends_frame_after_existing_destination_data() {
    let config = FramerConfig::default();
    let response = sample_response();
    let prefix = b"existing-buffer-prefix";

    let mut dst = BytesMut::from(prefix.as_slice());
    let prefix_len = dst.len();
    let mut framer = new_framer(&config);

    framer
        .encode(response.clone(), &mut dst)
        .expect("encoding response must succeed");

    assert_eq!(&dst[..prefix_len], prefix);
    assert_encoded_response(&dst[prefix_len..], &config, &response);
}

#[test]
fn encoder_appends_multiple_frames_without_cross_frame_bytes() {
    let config = FramerConfig::default();
    let first = sample_response();

    let mut second = Response::new(0x8765_4321, Bytes::from_static(b"/v1/health"));
    second.payload = Bytes::from_static(b"ok");
    second.headers.opcode = ResponseOpcode::Ok;

    let mut framer = new_framer(&config);
    let mut dst = BytesMut::new();

    framer
        .encode(first.clone(), &mut dst)
        .expect("first frame encoding must succeed");
    let first_frame_len = dst.len();

    framer
        .encode(second.clone(), &mut dst)
        .expect("second frame encoding must succeed");

    assert_encoded_response(&dst[..first_frame_len], &config, &first);
    assert_encoded_response(&dst[first_frame_len..], &config, &second);
}

#[test]
fn encoder_accepts_frame_at_exact_max_message_length_including_route() {
    let mut config = FramerConfig::default();
    config.max_message_length = 5;

    let mut response = Response::new(100, Bytes::from_static(b"abc"));
    response.payload = Bytes::from_static(b"de");

    let mut framer = new_framer(&config);
    let mut dst = BytesMut::new();

    framer
        .encode(response.clone(), &mut dst)
        .expect("route plus payload at the exact limit must be accepted");

    assert_encoded_response(&dst, &config, &response);
}

#[test]
fn encoder_rejects_frame_exceeding_max_message_length_including_route() {
    let mut config = FramerConfig::default();
    config.max_message_length = 5;

    let mut response = Response::new(101, Bytes::from_static(b"abc"));
    response.payload = Bytes::from_static(b"def");

    let mut framer = new_framer(&config);
    let mut dst = BytesMut::from(&b"prefix"[..]);
    let original_dst = dst.clone();

    let result = framer.encode(response, &mut dst);

    assert!(
        matches!(
            result,
            Err(ProtocolError::MessageTooLarge { message: 6, .. })
        ),
        "expected MessageTooLarge for route + payload greater than max_message_length"
    );
    assert_eq!(dst, original_dst, "failed encoding must not modify dst");
}

#[test]
fn encoder_rejects_route_longer_than_u8_without_modifying_destination() {
    let config = FramerConfig::default();
    let route = Bytes::from(vec![b'r'; u8::MAX as usize + 1]);
    let response = Response::new(102, route);

    let mut framer = new_framer(&config);
    let mut dst = BytesMut::from(&b"prefix"[..]);
    let original_dst = dst.clone();

    let result = framer.encode(response, &mut dst);

    assert!(
        matches!(result, Err(ProtocolError::InvalidFrame { .. })),
        "route length does not fit into the one-byte route_len field"
    );
    assert_eq!(dst, original_dst, "failed encoding must not modify dst");
}

#[test]
fn encoder_rejects_more_than_u8_max_options_without_modifying_destination() {
    let config = FramerConfig::default();
    let mut response = Response::new(103, Bytes::from_static(b"ROUTE"));
    response.options = (0..=u8::MAX)
        .map(|_| (Bytes::from_static(b"k"), Bytes::from_static(b"v")))
        .collect();

    let mut framer = new_framer(&config);
    let mut dst = BytesMut::from(&b"prefix"[..]);
    let original_dst = dst.clone();

    let result = framer.encode(response, &mut dst);

    assert!(
        matches!(result, Err(ProtocolError::InvalidFrame { .. })),
        "more than 255 options must be rejected"
    );
    assert_eq!(dst, original_dst, "failed encoding must not modify dst");
}

#[test]
fn encoder_rejects_empty_option_key_or_value_without_modifying_destination() {
    let config = FramerConfig::default();
    let invalid_options = [
        (Bytes::new(), Bytes::from_static(b"value")),
        (Bytes::from_static(b"key"), Bytes::new()),
    ];

    for (key, value) in invalid_options {
        let mut response = Response::new(104, Bytes::from_static(b"ROUTE"));
        response.options.push((key, value));

        let mut framer = new_framer(&config);
        let mut dst = BytesMut::from(&b"prefix"[..]);
        let original_dst = dst.clone();

        let result = framer.encode(response, &mut dst);

        assert!(
            matches!(result, Err(ProtocolError::InvalidFrame { .. })),
            "empty option key and value must be rejected"
        );
        assert_eq!(dst, original_dst, "failed encoding must not modify dst");
    }
}

#[test]
fn encoder_rejects_option_key_or_value_larger_than_u16_without_modifying_destination() {
    let config = FramerConfig::default();
    let too_large = Bytes::from(vec![b'x'; u16::MAX as usize + 1]);
    let invalid_options = [
        (too_large.clone(), Bytes::from_static(b"value")),
        (Bytes::from_static(b"key"), too_large),
    ];

    for (key, value) in invalid_options {
        let mut response = Response::new(105, Bytes::from_static(b"ROUTE"));
        response.options.push((key, value));

        let mut framer = new_framer(&config);
        let mut dst = BytesMut::from(&b"prefix"[..]);
        let original_dst = dst.clone();

        let result = framer.encode(response, &mut dst);

        assert!(
            matches!(result, Err(ProtocolError::InvalidFrame { .. })),
            "option key/value length does not fit into the u16 length fields"
        );
        assert_eq!(dst, original_dst, "failed encoding must not modify dst");
    }
}
