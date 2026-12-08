use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};

use crate::config::config::ConfigError::{MaxBatch, MaxConnections, MaxInFlight};

const MAX_SOCKET_BACKOFF: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub struct Config {
    pub address: SocketAddr,
    pub frame_config: FramerConfig,
    pub max_batch: u32,
    pub max_in_flight: u32,
    pub max_connections: u32,
    pub drain_timeout: Duration,
    pub shutdown_grace: Duration,
    pub request_timeout: Duration,
    pub write_timeout: Duration,
    pub socket_backoff: Duration,
    pub tls_config: Option<TlsConfig>,
    pub logging_config: LoggingConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsConfig {
    pub tls_certificate_path: String,
    pub tls_key_path: String,
    pub tls_handshake_timeout: Duration,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("max_connections must be > 0")]
    MaxConnections,
    #[error("max_in_flight must be > 0")]
    MaxInFlight,
    #[error("max_batch must be > 0")]
    MaxBatch,
    #[error("invalid framer config")]
    Framer,
    #[error("invalid port")]
    Port,
    #[error("invalid timeout value")]
    Timeout,
    #[error("invalid logging config")]
    Logging,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            address: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 8080),
            frame_config: FramerConfig::default(),
            max_batch: 255,
            max_in_flight: 1024,
            max_connections: 1024,
            drain_timeout: Duration::from_secs(2),
            shutdown_grace: Duration::from_secs(10),
            request_timeout: Duration::from_secs(10),
            write_timeout: Duration::from_secs(10),
            socket_backoff: Duration::from_millis(1),
            tls_config: None,
            logging_config: LoggingConfig::default(),
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.max_connections == 0 {
            return Err(MaxConnections);
        }

        if self.max_batch == 0 {
            return Err(MaxBatch);
        }

        if self.max_in_flight == 0 {
            return Err(MaxInFlight);
        }

        if self.frame_config.validate().is_err() {
            return Err(ConfigError::Framer);
        }

        if self.socket_backoff > MAX_SOCKET_BACKOFF {
            return Err(ConfigError::Timeout);
        }

        let tls_zero = if let Some(t) = &self.tls_config {
            t.tls_handshake_timeout.is_zero()
        } else {
            false
        };

        if self.request_timeout.is_zero()
            || self.shutdown_grace.is_zero()
            || self.write_timeout.is_zero()
            || self.drain_timeout.is_zero()
            || tls_zero
            || self.socket_backoff.is_zero()
        {
            return Err(ConfigError::Timeout);
        }

        self.logging_config.validate()?;

        Result::Ok(())
    }
}

pub const MMA_VERSION: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoggingConfig {
    pub enabled: bool,
    pub level: LogLevel,
    pub show_target: bool,
    pub ansi: bool,
    pub queue_capacity: u16,
    pub lossy: bool,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            level: LogLevel::Warn,
            show_target: true,
            ansi: false,
            queue_capacity: 32_768,
            lossy: true,
        }
    }
}

impl LoggingConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        if self.queue_capacity == 0 {
            return Err(ConfigError::Timeout);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FramerConfig {
    pub max_message_length: u32,
    pub opcode_pos: u8,
    pub version_pos: u8,
    pub route_len_pos: u8,
    pub options_count_pos: u8,
    pub options_key_first: bool,
    pub header_length: u8,
    pub big_bytes_config: BigBytesConfig,
    pub body_order: BodyOrder,
}

#[derive(Debug, Clone, Copy)]
pub enum BodyOrder {
    RouteOptionsPayload,
    RoutePayloadOptions,
    OptionsRoutePayload,
    OptionsPayloadRoute,
    PayloadRouteOptions,
    PayloadOptionsRoute,
}

#[derive(Debug, Clone, Copy)]
pub struct BigBytesConfig {
    pub payload_len_order: u8,
    pub options_len_order: u8,
    pub req_id_order: u8,
}

impl Default for BigBytesConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl BigBytesConfig {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            options_len_order: 1,
            payload_len_order: 2,
            req_id_order: 3,
        }
    }

    pub fn validate(&self) -> Result<(), ()> {
        let poses: [u8; 3] = [
            self.options_len_order,
            self.payload_len_order,
            self.req_id_order,
        ];
        if poses.contains(&0) {
            return Err(());
        }
        for item in poses {
            if poses.iter().filter(|&&x| x == item).count() > 1 || item > (3) {
                return Err(());
            }
        }

        Ok(())
    }
}

pub const MIN_HEADER_LEN: u8 = 17;
pub const RESERVED_SUFFIX: u8 = 12;
impl FramerConfig {
    pub fn validate(&self) -> Result<(), ()> {
        if self.max_message_length < 1 {
            return Err(());
        }
        if self.header_length < MIN_HEADER_LEN {
            return Err(());
        }
        let poses = [
            self.opcode_pos,
            self.version_pos,
            self.route_len_pos,
            self.options_count_pos,
        ];
        if poses.contains(&0) {
            return Err(());
        }
        for item in poses {
            if poses.iter().filter(|&&x| x == item).count() > 1
                || item > (self.header_length - RESERVED_SUFFIX)
            {
                return Err(());
            }
        }

        self.big_bytes_config.validate()?;

        Result::Ok(())
    }
}

impl Default for FramerConfig {
    fn default() -> Self {
        Self {
            opcode_pos: 1,
            version_pos: 2,
            max_message_length: 10 * 1000 * 1000,
            route_len_pos: 3,
            options_count_pos: 4,
            body_order: BodyOrder::RouteOptionsPayload,
            options_key_first: true,
            header_length: MIN_HEADER_LEN,
            big_bytes_config: BigBytesConfig::new(),
        }
    }
}
