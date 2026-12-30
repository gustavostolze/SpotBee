//! Orçamento compartilhado entre comandos, leitor e eventos. Reservamos
//! espaço para respostas, Stop e encerramento, mesmo com o cliente lento.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};

use crate::{Result, SpotibeeError};

const LIMIT: usize = 128;

struct Credit(Arc<AtomicUsize>);

impl Drop for Credit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

type Packet<T> = (T, Credit);

pub(super) struct Tx<T> {
    sender: mpsc::SyncSender<Packet<T>>,
    pending: Arc<AtomicUsize>,
}

impl<T> Clone for Tx<T> {
    fn clone(&self) -> Self {
        Self {
            sender: self.sender.clone(),
            pending: self.pending.clone(),
        }
    }
}

pub(super) struct Rx<T>(mpsc::Receiver<Packet<T>>);

pub(super) fn channel<T>() -> (Tx<T>, Rx<T>) {
    make(Arc::default())
}

fn make<T>(pending: Arc<AtomicUsize>) -> (Tx<T>, Rx<T>) {
    let (sender, rx) = mpsc::sync_channel(512);
    (Tx { sender, pending }, Rx(rx))
}

impl<T> Tx<T> {
    pub fn related<U>(&self) -> (Tx<U>, Rx<U>) {
        make(self.pending.clone())
    }

    pub fn saturated(&self) -> bool {
        self.pending.load(Ordering::Relaxed) >= LIMIT
    }

    pub fn send(&self, value: T) -> Result<()> {
        self.pending.fetch_add(1, Ordering::Relaxed);
        self.sender
            .try_send((value, Credit(self.pending.clone())))
            .map_err(|err| match err {
                mpsc::TrySendError::Full(_) => SpotibeeError::Busy,
                mpsc::TrySendError::Disconnected(_) => {
                    SpotibeeError::Queue("canal encerrado".into())
                }
            })
    }
}

impl<T> Rx<T> {
    pub fn try_recv(&self) -> std::result::Result<T, mpsc::TryRecvError> {
        self.0.try_recv().map(|p| p.0)
    }
    pub fn wait(&self) -> std::result::Result<T, mpsc::RecvTimeoutError> {
        self.0
            .recv_timeout(std::time::Duration::from_millis(25))
            .map(|p| p.0)
    }

    pub fn recv(&self) -> std::result::Result<T, mpsc::RecvError> {
        self.0.recv().map(|p| p.0)
    }
}

impl<T> Iterator for Rx<T> {
    type Item = T;
    fn next(&mut self) -> Option<T> {
        self.recv().ok()
    }
}
