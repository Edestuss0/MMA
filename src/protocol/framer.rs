use std::sync::Arc;

use crate::config::config::{
    BigBytesConfig, BodyOrder, ConfigError, FramerConfig, RESERVED_SUFFIX,
};
pub(crate) use crate::core::commands::{
    ProtocolError, Request, RequestHeaders, RequestOpcode, Response, ResponseHeaders,
};
use arc_swap::{ArcSwap, Cache};
use bytes::{Buf, BufMut, Bytes, BytesMut};
use tokio_util::codec::{Decoder, Encoder};

pub type SharedFramerConfig = Arc<ArcSwap<FramerConfig>>;

type FramerConfigCache = Cache<SharedFramerConfig, Arc<FramerConfig>>;

#[derive(Clone, Debug)]
pub struct Framer {
    pub config: SharedFramerConfig,
    config_cache: FramerConfigCache,
    cached_header: Option<RequestHeaders>,
    decode_cached_config: Option<Arc<FramerConfig>>,
}

impl Framer {
    pub fn new(cfg: SharedFramerConfig) -> Result<Self, ConfigError> {
        let mut config_cache = Cache::new(Arc::clone(&cfg));

        config_cache
            .load()
            .validate()
            .map_err(|()| ConfigError::Framer)?;

        Ok(Self {
            config: cfg,
            cached_header: None,
            decode_cached_config: None,
            config_cache,
        })
    }
}

impl Encoder<Response> for Framer {
    type Error = ProtocolError;

    fn encode(&mut self, item: Response, dst: &mut BytesMut) -> Result<(), Self::Error> {
        let frame_start = dst.len();

        let result = (|| {
            let config = self.config_cache.load().as_ref();

            let route_len =
                u8::try_from(item.route.len()).map_err(|_| ProtocolError::InvalidFrame {
                    message: "Route too large",
                    req_id: Some(item.headers.req_id),
                })?;

            let payload_len =
                u32::try_from(item.payload.len()).map_err(|_| ProtocolError::InvalidFrame {
                    message: "Payload too large",
                    req_id: Some(item.headers.req_id),
                })?;

            let options_count =
                u8::try_from(item.options.len()).map_err(|_| ProtocolError::InvalidFrame {
                    message: "Too many options",
                    req_id: Some(item.headers.req_id),
                })?;

            let options_size = item
                .options
                .iter()
                .try_fold(0usize, |total, (key, value)| {
                    if key.is_empty() || value.is_empty() {
                        return Err(ProtocolError::InvalidFrame {
                            message: "Option can't be empty",
                            req_id: Some(item.headers.req_id),
                        });
                    }

                    if key.len() > u16::MAX as usize || value.len() > u16::MAX as usize {
                        return Err(ProtocolError::InvalidFrame {
                            message: "Option too large",
                            req_id: Some(item.headers.req_id),
                        });
                    }

                    total
                        .checked_add(4)
                        .and_then(|len| len.checked_add(key.len()))
                        .and_then(|len| len.checked_add(value.len()))
                        .ok_or(ProtocolError::InvalidFrame {
                            message: "Options length overflow",
                            req_id: Some(item.headers.req_id),
                        })
                })?;

            let options_len =
                u32::try_from(options_size).map_err(|_| ProtocolError::InvalidFrame {
                    message: "Options too large",
                    req_id: Some(item.headers.req_id),
                })?;

            let body_length = item
                .route
                .len()
                .checked_add(item.payload.len())
                .and_then(|len| len.checked_add(options_size))
                .ok_or(ProtocolError::InvalidFrame {
                    message: "Frame length overflow",
                    req_id: Some(item.headers.req_id),
                })?;

            if body_length > config.max_message_length as usize {
                return Err(ProtocolError::MessageTooLarge {
                    message: body_length,
                    req_id: Some(item.headers.req_id),
                });
            }

            let header_length = config.header_length as usize;

            let frame_length =
                header_length
                    .checked_add(body_length)
                    .ok_or(ProtocolError::InvalidFrame {
                        message: "Frame length overflow",
                        req_id: Some(item.headers.req_id),
                    })?;

            let header_end =
                frame_start
                    .checked_add(header_length)
                    .ok_or(ProtocolError::InvalidFrame {
                        message: "Header position overflow",
                        req_id: Some(item.headers.req_id),
                    })?;

            dst.reserve(frame_length);
            dst.resize(header_end, 0);

            match &config.body_order {
                BodyOrder::OptionsPayloadRoute => {
                    encode_options(&item.options, &config, dst, Some(item.headers.req_id))?;
                    dst.put_slice(&item.payload);
                    dst.put_slice(&item.route);
                }
                BodyOrder::OptionsRoutePayload => {
                    encode_options(&item.options, &config, dst, Some(item.headers.req_id))?;
                    dst.put_slice(&item.route);
                    dst.put_slice(&item.payload);
                }
                BodyOrder::PayloadOptionsRoute => {
                    dst.put_slice(&item.payload);
                    encode_options(&item.options, &config, dst, Some(item.headers.req_id))?;
                    dst.put_slice(&item.route);
                }
                BodyOrder::PayloadRouteOptions => {
                    dst.put_slice(&item.payload);
                    dst.put_slice(&item.route);
                    encode_options(&item.options, &config, dst, Some(item.headers.req_id))?;
                }
                BodyOrder::RouteOptionsPayload => {
                    dst.put_slice(&item.route);
                    encode_options(&item.options, &config, dst, Some(item.headers.req_id))?;
                    dst.put_slice(&item.payload);
                }
                BodyOrder::RoutePayloadOptions => {
                    dst.put_slice(&item.route);
                    dst.put_slice(&item.payload);
                    encode_options(&item.options, &config, dst, Some(item.headers.req_id))?;
                }
            };

            encode_headers(
                &item.headers,
                options_count,
                options_len,
                payload_len,
                &config,
                dst,
                frame_start,
                route_len,
            )?;

            Ok(())
        })();

        if result.is_err() {
            dst.truncate(frame_start);
        }

        result
    }
}

impl Decoder for Framer {
    type Item = Request;
    type Error = ProtocolError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        if src.is_empty() {
            return Ok(None);
        }

        if self.decode_cached_config.is_none() {
            self.decode_cached_config = Some(Arc::clone(self.config_cache.load()));
        }

        let config = self
            .decode_cached_config
            .as_deref()
            .expect("Decoder config isn't initialized");

        if src.len() < config.header_length as usize {
            return Ok(None);
        }

        let headers: RequestHeaders = match &self.cached_header {
            Some(val) => val.clone(),
            None => match decode_headers(&src[..config.header_length as usize], &config) {
                Ok(value) => value,
                Err(e) => {
                    return Err(e);
                }
            },
        };

        let count = headers.options_count as usize;
        let options_len = headers.options_len as usize;

        if (count == 0 && options_len != 0)
            || (count != 0 && options_len < count * MIN_OPTION_LENGTH)
        {
            return Err(ProtocolError::InvalidFrame {
                message: "Invalid options format",
                req_id: Some(headers.req_id),
            });
        }

        let body_len = (headers.payload_len as usize)
            .checked_add(headers.route_len as usize)
            .and_then(|v| v.checked_add(headers.options_len as usize))
            .ok_or(ProtocolError::InvalidFrame {
                message: "Frame length overflow",
                req_id: Some(headers.req_id),
            })?;

        if body_len > config.max_message_length as usize {
            return Err(ProtocolError::MessageTooLarge {
                message: body_len,
                req_id: Some(headers.req_id),
            });
        }

        let frame_len = (config.header_length as usize)
            .checked_add(body_len)
            .ok_or(ProtocolError::InvalidFrame {
                message: "Frame length overflow",
                req_id: Some(headers.req_id),
            })?;

        if src.len() < frame_len {
            self.cached_header = Some(headers);
            return Ok(None);
        }

        src.advance(config.header_length as usize);

        let payload: Bytes;
        let route: Bytes;
        let options: Vec<(Bytes, Bytes)>;

        match &config.body_order {
            BodyOrder::OptionsPayloadRoute => {
                let option_bytes = src.split_to(headers.options_len as usize);
                options = decode_options(option_bytes, &config, &headers, Some(headers.req_id))?;
                payload = src.split_to(headers.payload_len as usize).freeze();
                route = src.split_to(headers.route_len as usize).freeze();
            }
            BodyOrder::OptionsRoutePayload => {
                let option_bytes = src.split_to(headers.options_len as usize);
                options = decode_options(option_bytes, &config, &headers, Some(headers.req_id))?;
                route = src.split_to(headers.route_len as usize).freeze();
                payload = src.split_to(headers.payload_len as usize).freeze();
            }
            BodyOrder::PayloadOptionsRoute => {
                payload = src.split_to(headers.payload_len as usize).freeze();
                let option_bytes = src.split_to(headers.options_len as usize);
                options = decode_options(option_bytes, &config, &headers, Some(headers.req_id))?;
                route = src.split_to(headers.route_len as usize).freeze();
            }
            BodyOrder::PayloadRouteOptions => {
                payload = src.split_to(headers.payload_len as usize).freeze();
                route = src.split_to(headers.route_len as usize).freeze();
                let option_bytes = src.split_to(headers.options_len as usize);
                options = decode_options(option_bytes, &config, &headers, Some(headers.req_id))?;
            }
            BodyOrder::RouteOptionsPayload => {
                route = src.split_to(headers.route_len as usize).freeze();
                let option_bytes = src.split_to(headers.options_len as usize);
                options = decode_options(option_bytes, &config, &headers, Some(headers.req_id))?;
                payload = src.split_to(headers.payload_len as usize).freeze();
            }
            BodyOrder::RoutePayloadOptions => {
                route = src.split_to(headers.route_len as usize).freeze();
                payload = src.split_to(headers.payload_len as usize).freeze();
                let option_bytes = src.split_to(headers.options_len as usize);
                options = decode_options(option_bytes, &config, &headers, Some(headers.req_id))?;
            }
        }
        self.cached_header = None;
        self.decode_cached_config = None;

        Ok(Some(Request {
            headers,
            payload,
            route,
            options,
        }))
    }
}

const MIN_OPTION_LENGTH: usize = 2 + 2 + 1 + 1;

fn encode_options(
    options: &[(Bytes, Bytes)],
    config: &FramerConfig,
    dst: &mut BytesMut,
    req_id: Option<u32>,
) -> Result<(), ProtocolError> {
    if config.options_key_first {
        for (key, value) in options {
            if key.is_empty() || value.is_empty() {
                return Err(ProtocolError::InvalidFrame {
                    message: "Option can't be empty",
                    req_id,
                });
            }

            if key.len() > u16::MAX as usize || value.len() > u16::MAX as usize {
                return Err(ProtocolError::InvalidFrame {
                    message: "Option too large",
                    req_id,
                });
            }

            dst.put_u16(key.len() as u16);
            dst.put_u16(value.len() as u16);

            dst.put_slice(key);
            dst.put_slice(value);
        }
    } else {
        for (key, value) in options {
            if key.is_empty() || value.is_empty() {
                return Err(ProtocolError::InvalidFrame {
                    message: "Option can't be empty",
                    req_id,
                });
            }

            if key.len() > u16::MAX as usize || value.len() > u16::MAX as usize {
                return Err(ProtocolError::InvalidFrame {
                    message: "Option too large",
                    req_id,
                });
            }

            dst.put_u16(key.len() as u16);
            dst.put_u16(value.len() as u16);

            dst.put_slice(value);
            dst.put_slice(key);
        }
    }

    Ok(())
}

fn decode_options(
    raw: BytesMut,
    config: &FramerConfig,
    headers: &RequestHeaders,
    req_id: Option<u32>,
) -> Result<Vec<(Bytes, Bytes)>, ProtocolError> {
    let count = headers.options_count as usize;

    if count == 0 {
        if !raw.is_empty() {
            return Err(ProtocolError::InvalidFrame {
                message: "Invalid options format",
                req_id,
            });
        }

        return Ok(Vec::new());
    }

    let mut raw = raw.freeze();
    let mut options = Vec::with_capacity(count);

    for _ in 0..count {
        if raw.len() < MIN_OPTION_LENGTH {
            return Err(ProtocolError::InvalidFrame {
                message: "Invalid options format",
                req_id,
            });
        }

        let key_len = raw.get_u16() as usize;
        let value_len = raw.get_u16() as usize;

        let data_len = key_len
            .checked_add(value_len)
            .ok_or(ProtocolError::InvalidFrame {
                message: "Option length overflow",
                req_id,
            })?;

        if key_len == 0 || value_len == 0 || raw.len() < data_len {
            return Err(ProtocolError::InvalidFrame {
                message: "Invalid options format",
                req_id,
            });
        }

        let (key, value) = if config.options_key_first {
            let key = raw.split_to(key_len);
            let value = raw.split_to(value_len);
            (key, value)
        } else {
            let value = raw.split_to(value_len);
            let key = raw.split_to(key_len);
            (key, value)
        };

        options.push((key, value));
    }

    if !raw.is_empty() {
        return Err(ProtocolError::InvalidFrame {
            message: "Trailing bytes in options",
            req_id,
        });
    }

    Ok(options)
}

fn encode_headers(
    headers: &ResponseHeaders,
    options_count: u8,
    options_len: u32,
    payload_len: u32,
    config: &FramerConfig,
    dst: &mut BytesMut,
    frame_start: usize,
    route_len: u8,
) -> Result<(), ProtocolError> {
    let hlen = config.header_length as usize;

    let frame_end = frame_start
        .checked_add(hlen)
        .ok_or(ProtocolError::InvalidFrame {
            message: "Header position overflow",
            req_id: None,
        })?;

    if dst.len() < frame_end {
        return Err(ProtocolError::InvalidFrame {
            message: "Header buffer is too short",
            req_id: None,
        });
    }

    let opcode = headers.opcode as u8;

    dst[frame_start + (config.version_pos - 1) as usize] = headers.version;

    dst[frame_start + (config.route_len_pos - 1) as usize] = route_len;

    dst[frame_start + (config.opcode_pos - 1) as usize] = opcode;

    dst[frame_start + (config.options_count_pos - 1) as usize] = options_count;

    encode_big_bytes(
        dst,
        frame_start,
        config.header_length,
        &config.big_bytes_config,
        (options_len, payload_len, headers.req_id),
    );

    Ok(())
}

fn encode_big_bytes(
    dst: &mut BytesMut,
    frame_start: usize,
    header_length: u8,
    config: &BigBytesConfig,
    vals: (u32, u32, u32),
) {
    let (options_len, payload_len, req_id) = vals;

    let big_bytes_start = frame_start + header_length as usize - RESERVED_SUFFIX as usize;

    let opt_pos = big_bytes_start + (config.options_len_order as usize - 1) * 4;
    let pay_pos = big_bytes_start + (config.payload_len_order as usize - 1) * 4;
    let req_pos = big_bytes_start + (config.req_id_order as usize - 1) * 4;

    dst[opt_pos..opt_pos + 4].copy_from_slice(&options_len.to_be_bytes());
    dst[pay_pos..pay_pos + 4].copy_from_slice(&payload_len.to_be_bytes());
    dst[req_pos..req_pos + 4].copy_from_slice(&req_id.to_be_bytes());
}

fn decode_big_bytes(bytes: &[u8; 12], config: &BigBytesConfig) -> Result<(u32, u32, u32), ()> {
    let val1 = u32::from_be_bytes(bytes[0..4].try_into().map_err(|_| ())?);
    let val2 = u32::from_be_bytes(bytes[4..8].try_into().map_err(|_| ())?);
    let val3 = u32::from_be_bytes(bytes[8..12].try_into().map_err(|_| ())?);

    let vals = [val1, val2, val3];

    let payload_len = vals[(config.payload_len_order - 1) as usize];
    let options_len = vals[(config.options_len_order - 1) as usize];
    let req_id = vals[(config.req_id_order - 1) as usize];

    Ok((payload_len, options_len, req_id))
}

fn decode_headers(bytes: &[u8], config: &FramerConfig) -> Result<RequestHeaders, ProtocolError> {
    if bytes.len() < config.header_length as usize {
        return Err(ProtocolError::InvalidFrame {
            message: "Headers slice is too short",
            req_id: None,
        });
    }

    let big_bytes: &[u8; RESERVED_SUFFIX as usize] = (&bytes
        [bytes.len() - RESERVED_SUFFIX as usize..])
        .try_into()
        .map_err(|_| ProtocolError::InvalidFrame {
            message: "Invalid big bytes trail",
            req_id: None,
        })?;

    let (payload_len, options_len, req_id) = decode_big_bytes(big_bytes, &config.big_bytes_config)
        .map_err(|()| ProtocolError::InvalidFrame {
            message: "Invalid big bytes trail",
            req_id: None,
        })?;

    let opcode: RequestOpcode = match bytes.get((config.opcode_pos - 1) as usize) {
        Some(&value) => match RequestOpcode::try_from(value) {
            Ok(value) => value,
            Err(()) => {
                return Err(ProtocolError::InvalidFrame {
                    message: "Invalid opcode",
                    req_id: Some(req_id),
                });
            }
        },
        None => {
            return Err(ProtocolError::InvalidFrame {
                message: "Opcode not found",
                req_id: Some(req_id),
            });
        }
    };

    let version: u8 = match bytes.get((config.version_pos - 1) as usize) {
        Some(value) => *value,
        None => {
            return Err(ProtocolError::InvalidFrame {
                message: "Version not found",
                req_id: Some(req_id),
            });
        }
    };

    let route_bytes = bytes.get((config.route_len_pos - 1) as usize);
    let route_len: u8 = match route_bytes {
        Some(value) => *value,
        None => {
            return Err(ProtocolError::InvalidFrame {
                message: "Route length not found",
                req_id: Some(req_id),
            });
        }
    };

    let options_count_bytes = bytes.get((config.options_count_pos - 1) as usize);
    let options_count: u8 = match options_count_bytes {
        Some(value) => *value,
        None => {
            return Err(ProtocolError::InvalidFrame {
                message: "Options count not found",
                req_id: Some(req_id),
            });
        }
    };

    Ok(RequestHeaders {
        opcode,
        version,
        payload_len,
        route_len,
        options_len,
        options_count,
        req_id,
    })
}
