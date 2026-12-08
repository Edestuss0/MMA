use crate::config::config::Config;
use crate::core::commands::ProtocolError;
use crate::core::commands::Response;
use crate::core::commands::SocketStatus;
use crate::core::router::Router;
use crate::network::context::ConnectionContext;
use crate::network::handling::handle_cmd;
use crate::network::handling::handle_fresh;
use crate::network::utils::writer;
use crate::protocol::framer::Framer;
use arc_swap::ArcSwap;
use bytes::Bytes;
use futures_util::StreamExt;
use std::panic;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::io::AsyncRead;
use tokio::io::AsyncWrite;
use tokio::sync::mpsc;
use tokio::sync::watch;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::codec::Framed;
use tokio_util::sync::CancellationToken;

pub trait AsyncConnection: AsyncRead + AsyncWrite + Unpin + Send + 'static {}

impl<T> AsyncConnection for T where T: AsyncRead + AsyncWrite + Unpin + Send + 'static {}

pub async fn serve_connection<S, F, T>(
    socket: S,
    router: Arc<Router>,
    mut config_receiver: watch::Receiver<Config>,
    semaphore: Arc<Semaphore>,
    stop: CancellationToken,
    kill: CancellationToken,
    conn_permit: OwnedSemaphorePermit,
    on_channel_connect: F,
    on_channel_disconnect: T,
) where
    S: AsyncConnection,
    F: Fn() -> Result<(SocketStatus, mpsc::Receiver<Response>), String> + Send + Sync + 'static,
    T: Fn(u32) -> Result<(), String> + Send + Sync + 'static,
{
    let mut config = config_receiver.borrow_and_update().clone();

    let framer_config = Arc::new(ArcSwap::from_pointee(config.frame_config.clone()));

    let framer = match Framer::new(Arc::clone(&framer_config)) {
        Ok(f) => f,
        Err(e) => {
            tracing::warn!(
                error = %e,
                "Cannot create framer"
            );
            return;
        }
    };
    let framed = Framed::new(socket, framer);

    let (sink, mut stream) = framed.split();
    let (tx, rx) = tokio::sync::mpsc::channel::<Response>(1000);
    let mut inflight = tokio::task::JoinSet::new();
    let mut writer = writer(sink, rx, config.max_batch, config.write_timeout);
    let mut writer_stopped = false;

    let context = Arc::new(ConnectionContext::new(
        tx.clone(),
        router,
        on_channel_connect,
        on_channel_disconnect,
    ));

    loop {
        let frame = tokio::select! {
            biased;
            () = kill.cancelled() => break,
            () = stop.cancelled() => break,
            () = context.disconnect.cancelled() => break,
            result = &mut writer => {
                writer_stopped = true;
                tracing::debug!(
                    error = ?result,
                    "Writer stopped"
                );
                break;
            },
            changed = config_receiver.changed() => {
                if changed.is_err() {
                    break;
                }

                let next_config = config_receiver
                    .borrow_and_update()
                    .clone();

                framer_config.store(Arc::new(next_config.frame_config.clone()));

                config = next_config;
                continue;
            },
            result = inflight.join_next(), if !inflight.is_empty() => {
                match result {
                    Some(Ok(())) => {}

                    Some(Err(error)) if error.is_cancelled() => {
                        tracing::debug!(
                "Inflight task cancelled"
            );
                    }

                    Some(Err(error)) if error.is_panic() => {
                        tracing::debug!(
                            error = %error,
                            "Inflight task panicked"
                        );
                    }

                    Some(Err(error)) => {
                         tracing::debug!(
                            error = %error,
                "Inflight task failed"
            );
                    }

                    None => {}
                }

                continue;
            },
            f = stream.next() => if let Some(f) = f { f } else {
                let status = SocketStatus::from_u64(context.socket_status.load(Ordering::Acquire));
                if let SocketStatus::Channel(id) = status
                    && let Err(e) = (context.on_channel_disconnect)(id) {
                        tracing::warn!(
                            error = %e,
                            "Error with channel disconnecting"
                        );
                    }
                break;
            },
        };

        match frame {
            Result::Ok(cmd) => {
                if let Err(r) = Router::validate_version(&cmd) {
                    if let Err(e) = tx.send(r).await {
                        tracing::warn!(
                            error = %e,
                            "Failed to send version error"
                        );
                    }
                    continue;
                }
                let permit_global = tokio::select! {
                    () = stop.cancelled() => break,
                    () = kill.cancelled() => break,
                    () = context.disconnect.cancelled() => break,

                    global = Arc::clone(&semaphore).acquire_owned() => {
                        match global {
                            Ok(permit) => permit,

                            Err(error) => {
                                tracing::warn!(
                                    error = %error,
                                    "Global semaphore closed"
                                );
                                break;
                            }
                        }
                    }
                };

                let tx = tx.clone();
                let req_id = cmd.headers.req_id;
                let route = cmd.route.clone();
                let request_timeout = config.request_timeout;
                let context = context.clone();
                if context.socket_status.load(Ordering::Acquire) == SocketStatus::Fresh.to_u64() {
                    let context_fresh = context.clone();
                    let fresh = tokio::select! {
                        biased;

                        () = kill.cancelled() => {
                            context.rollback_channel().await;
                            break;
                        }

                        () = stop.cancelled() => {
                            context.rollback_channel().await;
                            break;
                        }

                        result = tokio::time::timeout(
                            request_timeout,
                            handle_fresh(cmd, context_fresh),
                        ) => result,
                    };
                    match fresh {
                        Ok(r) => match r {
                            Ok(res) => {
                                if let Err(e) = tx.send(res).await {
                                    tracing::warn!(
                                        error = %e,
                                    );
                                }
                            }
                            Err(cmd) => {
                                inflight.spawn(async move {
                                    let _permit = permit_global;
                                    match tokio::time::timeout(
                                        request_timeout,
                                        handle_cmd(cmd, context),
                                    )
                                    .await
                                    {
                                        Ok(r) => {
                                            if r.is_some()
                                                && let Err(e) = tx.send(r.unwrap()).await
                                            {
                                                tracing::warn!(
                                                    error = %e,
                                                );
                                            }
                                        }
                                        Err(_) => {
                                            if let Err(e) =
                                                tx.send(Response::timeout(req_id, route)).await
                                            {
                                                tracing::warn!(
                                                    error = %e,
                                                );
                                            }
                                        }
                                    }
                                });
                            }
                        },
                        Err(_) => {
                            context.rollback_channel().await;
                            if let Err(e) = tx.send(Response::timeout(req_id, route)).await {
                                tracing::warn!(
                                    error = %e,
                                    "Cannot send timeout response"
                                );
                            }
                        }
                    }
                    continue;
                }

                inflight.spawn(async move {
                    let _permit = permit_global;
                    match tokio::time::timeout(request_timeout, handle_cmd(cmd, context)).await {
                        Ok(r) => {
                            if r.is_some()
                                && let Err(e) = tx.send(r.unwrap()).await
                            {
                                tracing::warn!(
                                    error = %e,
                                );
                            }
                        }
                        Err(_) => {
                            if let Err(e) = tx.send(Response::timeout(req_id, route)).await {
                                tracing::warn!(
                                    error = %e,
                                );
                            }
                        }
                    }
                });
            }
            Err(ProtocolError::Io(error)) => {
                tracing::warn!(
                    error = %error,
                    "Connection IO error"
                );
                break;
            }

            Err(error) => {
                let req_id = match &error {
                    ProtocolError::MessageTooLarge { req_id, .. }
                    | ProtocolError::InvalidFrame { req_id, .. }
                    | ProtocolError::InvalidMessageType { req_id, .. } => {
                        (*req_id).unwrap_or_default()
                    }

                    ProtocolError::InvalidUtf8 { req_id } => (*req_id).unwrap_or_default(),

                    ProtocolError::Io(_) => unreachable!(),
                };

                if let Err(e) = tx
                    .send(Response::bad_request(
                        req_id,
                        Some(Bytes::from(error.to_string())),
                        None,
                    ))
                    .await
                {
                    tracing::warn!(
                        error = %e,
                        "Failed to send protocol error"
                    );
                }

                break;
            }
        }
    }

    let drained = tokio::select! {
        biased;

        () = kill.cancelled() => {
            false
        }

        result = tokio::time::timeout(config.shutdown_grace, async {
            while let Some(r) = inflight.join_next().await {
                if let Err(e) = r {
                    tracing::warn!(
                    error = %e,
                    "Inflight task failed"
                );
                }
            }
        }) => result.is_ok()
    };

    if !drained {
        inflight.abort_all();
        while let Some(r) = inflight.join_next().await {
            if let Err(e) = r {
                tracing::warn!(
                    error = %e,
                    "Inflight task stopped"
                );
            }
        }
    }

    let task = match context.channel_task.lock() {
        Ok(mut slot) => slot.take(),
        Err(poisoned) => poisoned.into_inner().take(),
    };
    if let Some(task) = task {
        task.abort();
        let _ = task.await;
    }
    context.close_channel();
    drop(context);
    drop(tx);
    if !writer_stopped {
        if kill.is_cancelled() {
            writer.abort();
            let _ = writer.await;
        } else {
            match tokio::time::timeout(config.drain_timeout, &mut writer).await {
                Ok(result) => {
                    tracing::debug!(
                        result = ?result,
                        "Writer finished"
                    );
                }

                Err(_) => {
                    writer.abort();
                    let _ = writer.await;
                }
            }
        }
    }
    drop(conn_permit);
}
