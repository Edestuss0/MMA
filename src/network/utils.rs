use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use bytes::Bytes;
use futures_util::{SinkExt, stream::SplitSink};
use tokio::sync::mpsc::Receiver;
use tokio_util::codec::Framed;

use crate::{
    core::commands::{ProtocolError, Response, SocketStatus},
    network::network::AsyncConnection,
    protocol::framer::Framer,
};

pub fn change_socket_status(
    old: SocketStatus,
    new: SocketStatus,
    status: &AtomicU64,
) -> Result<(), ()> {
    if status
        .compare_exchange(
            SocketStatus::to_u64(old),
            SocketStatus::to_u64(new),
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_err()
    {
        return Err(());
    }
    Ok(())
}

pub fn writer<S>(
    mut sink: SplitSink<Framed<S, Framer>, Response>,
    mut rx: Receiver<Response>,
    max_batch: u32,
    timeout: Duration,
) -> tokio::task::JoinHandle<()>
where
    S: AsyncConnection,
{
    tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            let result = tokio::time::timeout(timeout, async {
                if let Err(e) = feed_response(frame, &mut sink).await {
                    return Err(e);
                }
                let mut count = 1;
                while count < max_batch {
                    match rx.try_recv() {
                        Result::Ok(x) => {
                            if let Err(e) = feed_response(x, &mut sink).await {
                                return Err(e);
                            }
                            count += 1;
                        }
                        Err(_) => break,
                    }
                }
                if let Err(e) = sink.flush().await {
                    return Err(e);
                }
                return Ok(());
            })
            .await;
            match result {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => {
                    tracing::error!(
                        error = %e,
                        "Writer error"
                    );
                    return;
                }
                Err(_) => {
                    tracing::error!("Writer timeout");
                    return;
                }
            }
        }
        if let Err(error) = tokio::time::timeout(timeout, sink.close()).await {
            tracing::error!(
                error = %error,
                "Writer close timeout"
            );
        }
    })
}

async fn feed_response<S>(
    res: Response,
    sink: &mut SplitSink<Framed<S, Framer>, Response>,
) -> Result<(), ProtocolError>
where
    S: AsyncConnection,
{
    let route = res.route.clone();
    match sink.feed(res).await {
        Ok(()) => {
            return Ok(());
        }

        Err(e) => {
            let (req_id, message) = match &e {
                ProtocolError::MessageTooLarge { message, req_id } => {
                    (req_id, Bytes::from(format!("Message too large: {message}")))
                }
                ProtocolError::InvalidFrame { message, req_id } => {
                    (req_id, Bytes::from(format!("Invalid frame: {message}")))
                }
                ProtocolError::InvalidMessageType { message, req_id } => (
                    req_id,
                    Bytes::from(format!("Invalid message type: {message}")),
                ),
                ProtocolError::InvalidUtf8 { req_id } => (req_id, Bytes::from("Invalid UTF8")),
                _ => {
                    return Err(e);
                }
            };

            if let Err(er) = sink
                .feed(Response::bad_request(
                    req_id.unwrap_or(0),
                    Some(message),
                    Some(route),
                ))
                .await
            {
                return Err(er);
            }

            Ok(())
        }
    }
}
