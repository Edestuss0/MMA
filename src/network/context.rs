use std::{
    panic::AssertUnwindSafe,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use futures_util::FutureExt;
use tokio::{
    sync::mpsc::{self, Sender},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

use crate::{
    core::{
        commands::{Request, Response, SocketStatus},
        router::Router,
    },
    network::utils::change_socket_status,
};

pub struct ConnectionContext<F, T> {
    pub on_channel_connect: F,
    pub on_channel_disconnect: T,
    pub socket_status: AtomicU64,
    pub disconnect: CancellationToken,
    pub channel_task: Mutex<Option<JoinHandle<()>>>,
    pub response_tx: Sender<Response>,
    pub router: Arc<Router>,
    channel_id: Mutex<Option<u32>>,
}

impl<F, T> ConnectionContext<F, T>
where
    F: Fn() -> Result<(SocketStatus, mpsc::Receiver<Response>), String> + Send + Sync,
    T: Fn(u32) -> Result<(), String> + Send + Sync,
{
    pub fn new(
        tx: Sender<Response>,
        router: Arc<Router>,
        on_channel_connect: F,
        on_channel_disconnect: T,
    ) -> Self {
        Self {
            channel_task: Mutex::new(None),
            disconnect: CancellationToken::new(),
            socket_status: AtomicU64::new(SocketStatus::to_u64(SocketStatus::Fresh)),
            on_channel_disconnect: on_channel_disconnect,
            on_channel_connect: on_channel_connect,
            response_tx: tx,
            router: router,
            channel_id: Mutex::new(None),
        }
    }

    pub async fn register_connect(&self, req: Request) -> Result<(), String> {
        if !matches!(
            SocketStatus::from_u64(self.socket_status.load(Ordering::Acquire)),
            SocketStatus::Fresh
        ) {
            return Err(String::from("Socket isn't fresh"));
        }

        if change_socket_status(
            SocketStatus::Fresh,
            SocketStatus::Connecting,
            &self.socket_status,
        )
        .is_err()
        {
            return Err(String::from("Socket isn't fresh"));
        }

        let (status, mut receiver) = match (self.on_channel_connect)() {
            Ok(s) => s,
            Err(e) => {
                self.socket_status
                    .store(SocketStatus::Fresh.to_u64(), Ordering::Release);
                return Err(format!("Error with connecting to channel: {e}"));
            }
        };

        let conn_id = if let SocketStatus::Channel(id) = status {
            id
        } else {
            self.socket_status
                .store(SocketStatus::Fresh.to_u64(), Ordering::Release);
            return Err(String::from("Cannot connect to channel"));
        };
        {
            let mut guard = self.channel_id.lock().unwrap_or_else(|p| p.into_inner());
            *guard = Some(conn_id);
        }

        if AssertUnwindSafe(self.router.on_channel_connect(req, conn_id))
            .catch_unwind()
            .await
            .is_err()
        {
            self.rollback_channel().await;
            return Err(String::from("Cannot handle channel connection"));
        }

        let tx_channel = self.response_tx.clone();

        let relay_task = tokio::spawn(async move {
            while let Some(message) = receiver.recv().await {
                if tx_channel.send(message).await.is_err() {
                    break;
                }
            }
        });

        let previous = {
            let mut slot = self.channel_task.lock().unwrap_or_else(|p| p.into_inner());

            slot.replace(relay_task)
        };

        if let Some(previous) = previous {
            previous.abort();

            if let Err(error) = previous.await {
                if !error.is_cancelled() {
                    tracing::warn!(
                        error = %error,
                        "Previous channel relay failed"
                    );
                }
            }
        }

        if change_socket_status(SocketStatus::Connecting, status, &self.socket_status).is_err() {
            self.rollback_channel().await;
            return Err(String::from("Cannot change socket status"));
        }
        Ok(())
    }

    pub async fn rollback_channel(&self) {
        let task = {
            let mut guard = self.channel_task.lock().unwrap_or_else(|p| p.into_inner());

            guard.take()
        };

        if let Some(task) = task {
            task.abort();

            if let Err(error) = task.await {
                if !error.is_cancelled() {
                    tracing::warn!(
                        error = %error,
                        "Channel relay task failed"
                    );
                }
            }
        }

        self.close_channel();
        self.socket_status
            .store(SocketStatus::Fresh.to_u64(), Ordering::Release);
    }

    pub fn disconnect(&self) {
        self.disconnect.cancel();
    }

    pub fn close_channel(&self) {
        let id = {
            let mut guard = self.channel_id.lock().unwrap_or_else(|p| p.into_inner());

            guard.take()
        };

        if let Some(id) = id {
            if let Err(error) = (self.on_channel_disconnect)(id) {
                tracing::warn!(
                    error = %error,
                    "Channel disconnect failed"
                );
            }
        }
    }
}
