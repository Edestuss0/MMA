use std::io;
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use tracing_core::{Metadata, Subscriber, subscriber::Interest};

use tracing_appender::non_blocking::{NonBlockingBuilder, WorkerGuard};

use tracing_subscriber::{
    Layer,
    filter::LevelFilter,
    fmt,
    layer::{Context, Filter},
    prelude::*,
};

use crate::config::config::{LogLevel, LoggingConfig};

fn configured_level(config: &LoggingConfig) -> u8 {
    if !config.enabled {
        return 0;
    }

    match config.level {
        LogLevel::Error => 1,
        LogLevel::Warn => 2,
        LogLevel::Info => 3,
        LogLevel::Debug => 4,
        LogLevel::Trace => 5,
    }
}

fn event_level(level: &tracing::Level) -> u8 {
    if level == &tracing::Level::ERROR {
        1
    } else if level == &tracing::Level::WARN {
        2
    } else if level == &tracing::Level::INFO {
        3
    } else if level == &tracing::Level::DEBUG {
        4
    } else {
        5
    }
}

#[derive(Clone, Debug)]
struct AtomicLevelFilter {
    level: Arc<AtomicU8>,
}

impl<S> Filter<S> for AtomicLevelFilter
where
    S: Subscriber,
{
    fn enabled(&self, metadata: &Metadata<'_>, _ctx: &Context<'_, S>) -> bool {
        let configured = self.level.load(Ordering::Relaxed);
        let actual = event_level(metadata.level());

        actual <= configured
    }

    fn callsite_enabled(&self, _metadata: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::TRACE)
    }
}

pub struct LoggingRuntime {
    _worker_guard: WorkerGuard,
}

pub fn init_logging(
    config: &LoggingConfig,
) -> Result<LoggingRuntime, Box<dyn std::error::Error + Send + Sync>> {
    if config.queue_capacity == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Logging queue capacity must be greater than zero",
        )
        .into());
    }

    let (writer, worker_guard) = NonBlockingBuilder::default()
        .buffered_lines_limit(config.queue_capacity as usize)
        .lossy(config.lossy)
        .thread_name("mma-logging")
        .finish(io::stdout());

    let level = Arc::new(AtomicU8::new(configured_level(config)));

    let filter = AtomicLevelFilter {
        level: Arc::clone(&level),
    };

    let fmt_layer = fmt::layer()
        .compact()
        .with_target(config.show_target)
        .with_ansi(config.ansi)
        .with_writer(writer)
        .with_filter(filter);

    tracing_subscriber::registry().with(fmt_layer).try_init()?;

    Ok(LoggingRuntime {
        _worker_guard: worker_guard,
    })
}
