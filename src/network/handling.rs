use std::{
    panic::AssertUnwindSafe,
    sync::{Arc, atomic::Ordering},
};

use bytes::Bytes;
use futures_util::FutureExt;
use tokio::sync::mpsc;

use crate::{
    core::{
        commands::{Request, RequestOpcode, Response, SocketStatus},
        router::ReservedRoutes,
    },
    network::{context::ConnectionContext, utils::change_socket_status},
};

pub async fn handle_fresh<F, T>(
    cmd: Request,
    context: Arc<ConnectionContext<F, T>>,
) -> Result<Response, Request>
where
    F: Fn() -> Result<(SocketStatus, mpsc::Receiver<Response>), String> + Send + Sync + 'static,
    T: Fn(u32) -> Result<(), String> + Send + Sync + 'static,
{
    let req_id = cmd.headers.req_id;
    let route = cmd.route.clone();

    match &cmd.headers.opcode {
        RequestOpcode::ChannelConnect => {
            if cmd.route == ReservedRoutes::CHANNEL_CONNECT.as_bytes() {
                if let Err(e) = context.register_connect(cmd).await {
                    let mut response = Response::internal_error(req_id, route);
                    response.payload = Bytes::from(e);
                    return Ok(response);
                }

                return Ok(Response::channel_connected(req_id, route));
            } else {
                return Ok(Response::bad_request(
                    req_id,
                    Some(Bytes::from("Route must match the opcode")),
                    Some(route),
                ));
            }
        }
        RequestOpcode::Once => {
            match change_socket_status(
                SocketStatus::Fresh,
                SocketStatus::Once,
                &context.socket_status,
            ) {
                Ok(_) => {
                    return Err(cmd);
                }
                Err(_) => {
                    let mut response = Response::internal_error(req_id, route);
                    response.payload = Bytes::from("Cannot change the socket status");
                    return Ok(response);
                }
            };
        }
        _ => {
            return Ok(Response::bad_request(
                req_id,
                Some(Bytes::from("Socket status mismatch")),
                Some(route),
            ));
        }
    }
}

pub async fn handle_cmd<F, T>(
    cmd: Request,
    context: Arc<ConnectionContext<F, T>>,
) -> Option<Response>
where
    F: Fn() -> Result<(SocketStatus, mpsc::Receiver<Response>), String> + Send + Sync + 'static,
    T: Fn(u32) -> Result<(), String> + Send + Sync + 'static,
{
    let req_id = cmd.headers.req_id;
    let route = cmd.route.clone();

    let status = SocketStatus::from_u64(context.socket_status.load(Ordering::Acquire));

    match status {
        SocketStatus::Once => {
            if cmd.headers.opcode == RequestOpcode::Once {
                let response = match AssertUnwindSafe(context.router.handle(cmd))
                    .catch_unwind()
                    .await
                {
                    Ok(response) => response,
                    Err(_) => Response::internal_error(req_id, route),
                };

                return Some(response);
            }
            return Some(Response::connection_type_mismatch(req_id, route));
        }
        SocketStatus::Channel(conn_id) => match cmd.headers.opcode {
            RequestOpcode::ChannelConnect => {
                return Some(Response::conflict(
                    req_id,
                    Bytes::from("Channel already connected"),
                    route,
                ));
            }
            RequestOpcode::ChannelMessage => {
                if &route == ReservedRoutes::CHANNEL_DISCONNECT.as_bytes() {
                    let hook_failed =
                        AssertUnwindSafe(context.router.on_channel_disconnect(cmd, conn_id))
                            .catch_unwind()
                            .await
                            .is_err();
                    context.disconnect();
                    if hook_failed {
                        return Some(Response::internal_error(req_id, route));
                    }
                    return None;
                }
                match AssertUnwindSafe(context.router.handle_channel(cmd, &conn_id))
                    .catch_unwind()
                    .await
                {
                    Result::Ok(Result::Err(r)) => {
                        return Some(r);
                    }
                    Err(_) => {
                        return Some(Response::internal_error(req_id, route));
                    }
                    _ => {}
                }
            }
            RequestOpcode::Once => {
                return Some(Response::connection_type_mismatch(req_id, route));
            }
        },
        _ => {
            return None;
        }
    }

    None
}
