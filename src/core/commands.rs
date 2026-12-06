use crate::config::config::MMA_VERSION;
use crate::core::commands::ResponseOpcode::{
    BadRequest, ChannelConnected, ChannelMessage, Conflict, Forbidden, InternalError, NotFound, Ok,
    Shutdown, Timeout, Unauthorized,
};
use bytes::Bytes;
use std::io;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub headers: RequestHeaders,
    pub payload: Bytes,
    pub route: Bytes,
    pub options: Vec<(Bytes, Bytes)>,
}

impl Request {
    pub fn payload_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.payload).ok()
    }

    pub fn get_option_raw(&self, key: &str) -> Option<Bytes> {
        find_option(&self.options, key.as_bytes()).cloned()
    }

    pub fn get_option_str(&self, key: &str) -> Option<&str> {
        find_option(&self.options, key.as_bytes()).and_then(|value| std::str::from_utf8(value).ok())
    }

    pub fn get_option_bool(&self, key: &str) -> Option<bool> {
        match find_option(&self.options, key.as_bytes())?.as_ref() {
            [0] => Some(false),
            [1] => Some(true),
            _ => None,
        }
    }

    pub fn get_option_i32(&self, key: &str) -> Option<i32> {
        Some(i32::from_be_bytes(decode_option::<4>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_u32(&self, key: &str) -> Option<u32> {
        Some(u32::from_be_bytes(decode_option::<4>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_i16(&self, key: &str) -> Option<i16> {
        Some(i16::from_be_bytes(decode_option::<2>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_u16(&self, key: &str) -> Option<u16> {
        Some(u16::from_be_bytes(decode_option::<2>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_i8(&self, key: &str) -> Option<i8> {
        Some(i8::from_be_bytes(decode_option::<1>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_u8(&self, key: &str) -> Option<u8> {
        Some(u8::from_be_bytes(decode_option::<1>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_i128(&self, key: &str) -> Option<i128> {
        Some(i128::from_be_bytes(decode_option::<16>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_u128(&self, key: &str) -> Option<u128> {
        Some(u128::from_be_bytes(decode_option::<16>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_i64(&self, key: &str) -> Option<i64> {
        Some(i64::from_be_bytes(decode_option::<8>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_u64(&self, key: &str) -> Option<u64> {
        Some(u64::from_be_bytes(decode_option::<8>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_f32(&self, key: &str) -> Option<f32> {
        Some(f32::from_be_bytes(decode_option::<4>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_f64(&self, key: &str) -> Option<f64> {
        Some(f64::from_be_bytes(decode_option::<8>(
            &self.options,
            key.as_bytes(),
        )?))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestHeaders {
    pub opcode: RequestOpcode,
    pub version: u8,
    pub payload_len: u32,
    pub route_len: u8,
    pub options_len: u32,
    pub options_count: u8,
    pub req_id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestOpcode {
    Once = 2,
    ChannelConnect = 1,
    ChannelMessage = 3,
}

impl TryFrom<u8> for RequestOpcode {
    type Error = ();

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            2 => Result::Ok(Self::Once),
            1 => Result::Ok(Self::ChannelConnect),
            3 => Result::Ok(Self::ChannelMessage),
            _ => Err(()),
        }
    }
}

#[derive(Error, Debug)]
pub enum ProtocolError {
    #[error("IO error: {0}")]
    Io(#[from] io::Error),
    #[error("Invalid message type: {message}")]
    InvalidMessageType { message: u8, req_id: Option<u32> },
    #[error("Invalid UTF-8 in key")]
    InvalidUtf8 { req_id: Option<u32> },
    #[error("Invalid frame: {message}")]
    InvalidFrame {
        message: &'static str,
        req_id: Option<u32>,
    },
    #[error("Message too large: {message} bytes")]
    MessageTooLarge { message: usize, req_id: Option<u32> },
}

#[derive(Debug, Clone)]
pub struct ResponseHeaders {
    pub opcode: ResponseOpcode,
    pub version: u8,
    pub req_id: u32,
}

#[derive(Debug)]
pub struct OptionValue {
    pub key: Bytes,
    pub value: Bytes,
}

pub const RESPONSE_OPCODES_COUNT: usize = 11;

#[derive(Debug, Clone, Eq, Hash, PartialEq, Copy)]
pub enum ResponseOpcode {
    Ok = 1,
    BadRequest = 2,
    Unauthorized = 3,
    Forbidden = 4,
    NotFound = 5,
    Conflict = 6,
    InternalError = 7,
    ChannelMessage = 8,
    Shutdown = 9,
    ChannelConnected = 10,
    Timeout = 11,
}

impl ResponseOpcode {
    #[must_use]
    pub const fn from_number(number: u8) -> Option<Self> {
        match number {
            1 => Some(Ok),
            2 => Some(BadRequest),
            3 => Some(Unauthorized),
            4 => Some(Forbidden),
            5 => Some(NotFound),
            6 => Some(Conflict),
            7 => Some(InternalError),
            8 => Some(ChannelMessage),
            9 => Some(Shutdown),
            10 => Some(ChannelConnected),
            11 => Some(Timeout),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub headers: ResponseHeaders,
    pub payload: Bytes,
    pub options: Vec<(Bytes, Bytes)>,
    pub route: Bytes,
}

impl Response {
    #[must_use]
    pub const fn new(req_id: u32, route: Bytes) -> Self {
        Self {
            headers: ResponseHeaders {
                version: MMA_VERSION,
                req_id,
                opcode: ResponseOpcode::Ok,
            },
            payload: Bytes::new(),
            options: vec![],
            route: route,
        }
    }

    pub const fn set_status(&mut self, status: ResponseOpcode) {
        self.headers.opcode = status;
    }

    pub fn set_payload(&mut self, payload: Bytes) {
        self.payload = payload;
    }

    pub fn set_route(&mut self, route: Bytes) {
        self.route = route;
    }

    fn set_option(&mut self, key: &[u8], value: Bytes) {
        if let Some((_, existing_value)) = self
            .options
            .iter_mut()
            .find(|(existing_key, _)| existing_key.as_ref() == key)
        {
            *existing_value = value;
        } else {
            self.options.push((Bytes::copy_from_slice(key), value));
        }
    }

    pub fn set_option_raw(&mut self, key: &str, value: &[u8]) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(value));
    }

    pub fn set_option_str(&mut self, key: &str, value: &str) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(value.as_bytes()));
    }

    pub fn set_option_i32(&mut self, key: &str, value: i32) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&value.to_be_bytes()));
    }

    pub fn set_option_u32(&mut self, key: &str, value: u32) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&value.to_be_bytes()));
    }

    pub fn set_option_i16(&mut self, key: &str, value: i16) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&value.to_be_bytes()));
    }

    pub fn set_option_u16(&mut self, key: &str, value: u16) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&value.to_be_bytes()));
    }

    pub fn set_option_i8(&mut self, key: &str, value: i8) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&value.to_be_bytes()));
    }

    pub fn set_option_u8(&mut self, key: &str, value: u8) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&value.to_be_bytes()));
    }

    pub fn set_option_i64(&mut self, key: &str, value: i64) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&value.to_be_bytes()));
    }

    pub fn set_option_u64(&mut self, key: &str, value: u64) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&value.to_be_bytes()));
    }

    pub fn set_option_i128(&mut self, key: &str, value: i128) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&value.to_be_bytes()));
    }

    pub fn set_option_u128(&mut self, key: &str, value: u128) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&value.to_be_bytes()));
    }

    pub fn set_option_f32(&mut self, key: &str, value: f32) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&value.to_be_bytes()));
    }

    pub fn set_option_f64(&mut self, key: &str, value: f64) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&value.to_be_bytes()));
    }

    pub fn set_option_bool(&mut self, key: &str, value: bool) {
        self.set_option(key.as_bytes(), Bytes::copy_from_slice(&[u8::from(value)]));
    }

    pub fn get_option_raw(&self, key: &str) -> Option<Bytes> {
        find_option(&self.options, key.as_bytes()).cloned()
    }

    pub fn get_option_str(&self, key: &str) -> Option<&str> {
        find_option(&self.options, key.as_bytes()).and_then(|value| std::str::from_utf8(value).ok())
    }

    pub fn get_option_bool(&self, key: &str) -> Option<bool> {
        match find_option(&self.options, key.as_bytes())?.as_ref() {
            [0] => Some(false),
            [1] => Some(true),
            _ => None,
        }
    }

    pub fn get_option_i32(&self, key: &str) -> Option<i32> {
        Some(i32::from_be_bytes(decode_option::<4>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_u32(&self, key: &str) -> Option<u32> {
        Some(u32::from_be_bytes(decode_option::<4>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_i16(&self, key: &str) -> Option<i16> {
        Some(i16::from_be_bytes(decode_option::<2>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_u16(&self, key: &str) -> Option<u16> {
        Some(u16::from_be_bytes(decode_option::<2>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_i8(&self, key: &str) -> Option<i8> {
        Some(i8::from_be_bytes(decode_option::<1>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_u8(&self, key: &str) -> Option<u8> {
        Some(u8::from_be_bytes(decode_option::<1>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_i128(&self, key: &str) -> Option<i128> {
        Some(i128::from_be_bytes(decode_option::<16>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_u128(&self, key: &str) -> Option<u128> {
        Some(u128::from_be_bytes(decode_option::<16>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_i64(&self, key: &str) -> Option<i64> {
        Some(i64::from_be_bytes(decode_option::<8>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_u64(&self, key: &str) -> Option<u64> {
        Some(u64::from_be_bytes(decode_option::<8>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_f32(&self, key: &str) -> Option<f32> {
        Some(f32::from_be_bytes(decode_option::<4>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    pub fn get_option_f64(&self, key: &str) -> Option<f64> {
        Some(f64::from_be_bytes(decode_option::<8>(
            &self.options,
            key.as_bytes(),
        )?))
    }

    #[must_use]
    pub fn graceful_shutdown_response(req_id: u32, route: Bytes) -> Self {
        Self {
            headers: ResponseHeaders {
                version: MMA_VERSION,
                req_id,
                opcode: ResponseOpcode::Shutdown,
            },
            payload: Bytes::from("Server has been closed"),
            options: vec![],
            route: route,
        }
    }

    #[must_use]
    pub fn internal_error(req_id: u32, route: Bytes) -> Self {
        Self {
            headers: ResponseHeaders {
                version: MMA_VERSION,
                req_id,
                opcode: ResponseOpcode::InternalError,
            },
            payload: Bytes::from("Internal server error"),
            options: vec![],
            route: route,
        }
    }

    pub fn bad_request(req_id: u32, payload: Option<Bytes>, route: Option<Bytes>) -> Self {
        Self {
            headers: ResponseHeaders {
                version: MMA_VERSION,
                req_id,
                opcode: ResponseOpcode::BadRequest,
            },
            payload: match payload {
                Some(p) => p,
                None => Bytes::from("Bad request"),
            },
            options: vec![],
            route: if let Some(r) = route { r } else { Bytes::new() },
        }
    }

    #[must_use]
    pub fn connection_type_mismatch(req_id: u32, route: Bytes) -> Self {
        Self {
            headers: ResponseHeaders {
                version: MMA_VERSION,
                req_id,
                opcode: ResponseOpcode::BadRequest,
            },
            payload: Bytes::from("Connection type mismatch"),
            options: vec![],
            route: route,
        }
    }

    #[must_use]
    pub fn channel_connected(req_id: u32, route: Bytes) -> Self {
        Self {
            headers: ResponseHeaders {
                version: MMA_VERSION,
                req_id,
                opcode: ResponseOpcode::ChannelConnected,
            },
            payload: Bytes::from("Channel connected successfully"),
            options: vec![],
            route: route,
        }
    }

    pub const fn conflict(req_id: u32, payload: Bytes, route: Bytes) -> Self {
        Self {
            headers: ResponseHeaders {
                version: MMA_VERSION,
                req_id,
                opcode: ResponseOpcode::Conflict,
            },
            payload,
            options: vec![],
            route: route,
        }
    }

    #[must_use]
    pub fn timeout(req_id: u32, route: Bytes) -> Self {
        Self {
            headers: ResponseHeaders {
                version: MMA_VERSION,
                req_id,
                opcode: ResponseOpcode::Timeout,
            },
            payload: Bytes::from("Timeout error"),
            options: vec![],
            route: route,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum SocketStatus {
    Fresh,
    Once,
    Channel(u32),
    Connecting,
}

impl SocketStatus {
    #[must_use]
    pub fn to_u64(self) -> u64 {
        match self {
            Self::Fresh => 0,
            Self::Once => 1_u64 << 32,
            Self::Channel(id) => (2_u64 << 32) | u64::from(id),
            Self::Connecting => 3_u64 << 32,
        }
    }

    #[must_use]
    pub const fn from_u64(value: u64) -> Self {
        match value >> 32 {
            0 => Self::Fresh,
            1 => Self::Once,
            2 => Self::Channel(value as u32),
            3 => Self::Connecting,
            _ => Self::Fresh,
        }
    }
}

fn find_option<'a>(options: &'a [(Bytes, Bytes)], key: &[u8]) -> Option<&'a Bytes> {
    options
        .iter()
        .find(|(existing_key, _)| existing_key.as_ref() == key)
        .map(|(_, value)| value)
}

fn decode_option<const N: usize>(options: &[(Bytes, Bytes)], key: &[u8]) -> Option<[u8; N]> {
    find_option(options, key)?.as_ref().try_into().ok()
}
