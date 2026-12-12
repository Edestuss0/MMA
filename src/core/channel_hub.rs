use std::{
    collections::{HashMap, hash_map::Entry},
    sync::RwLock,
};

use tokio::sync::mpsc;

use crate::core::commands::{Response, ResponseOpcode};

#[derive(Debug, Default)]
pub struct ChannelHub {
    channels: RwLock<HashMap<u32, mpsc::Sender<Response>>>,
}

impl ChannelHub {
    pub fn register(&self, id: u32, sender: mpsc::Sender<Response>) -> Result<(), String> {
        if id == 0 {
            return Err(String::from("0 can't be channel id"));
        }
        let mut guard = self
            .channels
            .write()
            .map_err(|_| String::from("Cannot get access to list of channels"))?;
        match guard.entry(id) {
            Entry::Vacant(slot) => {
                slot.insert(sender);
                Ok(())
            }
            Entry::Occupied(_) => Err(format!("Channel id {id} is already registered")),
        }
    }

    pub fn disconnect(&self, id: u32) -> Result<(), String> {
        let mut guard = self
            .channels
            .write()
            .map_err(|_| String::from("Cannot get access to list of channels"))?;
        guard.remove(&id);
        Ok(())
    }

    pub async fn send(&self, id: u32, item: Response) -> Result<(), String> {
        validate_response(&item)?;
        if id == 0 {
            let channels = {
                let guard = self
                    .channels
                    .read()
                    .map_err(|_| String::from("Cannot get access to list of channel"))?;
                guard.values().cloned().collect::<Vec<_>>()
            };

            for sender in channels {
                if sender.send(item.clone()).await.is_err() {
                    return Err(String::from("Error with sending"));
                }
            }
        } else {
            let sender = {
                let guard = self
                    .channels
                    .read()
                    .map_err(|_| String::from("Cannot get access to list of channel"))?;

                match guard.get(&id).cloned() {
                    Some(s) => s,
                    None => {
                        return Err(String::from("No such channel"));
                    }
                }
            };

            if sender.send(item).await.is_err() {
                return Err(String::from("Error with sending"));
            }
        }

        Ok(())
    }

    pub fn try_send(&self, id: u32, item: Response) -> Result<(), String> {
        validate_response(&item)?;
        if id == 0 {
            let senders = {
                let guard = self
                    .channels
                    .read()
                    .map_err(|_| String::from("Cannot get access to list of channel"))?;

                guard.values().cloned().collect::<Vec<_>>()
            };

            let total = senders.len();
            let mut delivered = 0;
            let mut failed = 0;

            for sender in senders {
                match sender.try_send(item.clone()) {
                    Ok(()) => delivered += 1,
                    Err(e) => {
                        failed += 1;
                        tracing::warn!(
                            error = %e,
                            "Broadcast error"
                        );
                    }
                }
            }

            if failed == 0 {
                return Ok(());
            }
            return Err(format!(
                "Partial broadcast: {delivered}/{total} channels accepted the message"
            ));
        } else {
            let sender = {
                let guard = self
                    .channels
                    .read()
                    .map_err(|_| String::from("Cannot get access to list of channel"))?;

                match guard.get(&id).cloned() {
                    Some(s) => s,
                    None => {
                        return Err(String::from("No such channel"));
                    }
                }
            };

            if sender.try_send(item).is_err() {
                return Err(String::from("Error with sending"));
            }
        }

        Ok(())
    }
}

fn validate_response(req: &Response) -> Result<(), String> {
    if req.headers.opcode != ResponseOpcode::ChannelMessage {
        return Err(String::from("Invalid response opcode"));
    }
    Ok(())
}
