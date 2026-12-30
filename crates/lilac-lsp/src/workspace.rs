//! The language server inside another program: the messages are the ones it speaks
//! over standard input and output, and go through memory instead.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use lsp_server::{Connection, Message, Notification};

use crate::compile::guarded;

/// A server on threads of its own. Every function may be called from any thread, and
/// several at once.
#[derive(Debug)]
pub struct Workspace {
    /// `None` once it is closed.
    to_server: Mutex<Option<Sender<Message>>>,
    from_server: Receiver<Message>,
    closing: Arc<AtomicBool>,
    server: Mutex<Option<JoinHandle<()>>>,
}

impl Workspace {
    /// Starts one. It waits for `initialize`, as every language server does.
    ///
    /// # Errors
    ///
    /// When the system starts no thread.
    pub fn open() -> io::Result<Self> {
        Self::open_with(|| {})
    }

    /// [`Workspace::open`], with what has the memory allocator give back what it has free.
    ///
    /// # Errors
    ///
    /// When the system starts no thread.
    pub fn open_with(tidy: fn()) -> io::Result<Self> {
        let (connection, client) = Connection::memory();
        let closing = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&closing);
        let server = std::thread::Builder::new()
            .name("lilac-workspace".to_owned())
            .stack_size(lilac_driver::COMPILE_STACK_BYTES)
            .spawn(move || serve(connection, seen, tidy))?;
        Ok(Self {
            to_server: Mutex::new(Some(client.sender)),
            from_server: client.receiver,
            closing,
            server: Mutex::new(Some(server)),
        })
    }

    /// Gives it the message `text`, which is JSON without a header. False when that is
    /// no message, or when the server has ended.
    #[must_use]
    pub fn send(&self, text: &str) -> bool {
        let Ok(message) = serde_json::from_str::<Message>(text) else {
            return false;
        };
        lock(&self.to_server)
            .as_ref()
            .is_some_and(|server| server.send(message).is_ok())
    }

    /// Its next message, waited for at most this long. `None` when there is none by then,
    /// and at once when the server has ended and everything it said was taken.
    #[must_use]
    pub fn receive(&self, wait: Duration) -> Option<String> {
        let message = if wait.is_zero() {
            self.from_server.try_recv().ok()
        } else {
            self.from_server.recv_timeout(wait).ok()
        };
        message.as_ref().and_then(text_of)
    }

    /// Whether the server goes on: not after `exit`, a wrong beginning, or
    /// [`Workspace::close`].
    #[must_use]
    pub fn is_running(&self) -> bool {
        lock(&self.server)
            .as_ref()
            .is_some_and(|server| !server.is_finished())
    }

    /// Ends the server, whatever it is doing, and returns once all of its threads are
    /// gone. Who waits in [`Workspace::receive`] gets `None`.
    pub fn close(&self) {
        self.closing.store(true, Ordering::Relaxed);
        // The server wakes up when nobody can send to it any more.
        drop(lock(&self.to_server).take());
        let mut server = lock(&self.server);
        if let Some(server) = server.take() {
            // `serve` lets no panic out.
            let _ = server.join();
        }
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.close();
    }
}

/// Answers until the client is gone. A panic is an error for the client to show, and the
/// server goes on with what it had.
fn serve(connection: Connection, closing: Arc<AtomicBool>, tidy: fn()) {
    let client = connection.sender.clone();
    let mut server = match guarded(|| crate::start(connection)) {
        Ok(Ok(server)) => server,
        Ok(Err(_)) => return,
        Err(panic) => {
            let params = serde_json::json!({
                "type": 1,
                "message": format!("The Lilac language server can't start. {panic}"),
            });
            let _ = client.send(Message::Notification(Notification {
                method: "window/showMessage".to_owned(),
                params,
            }));
            return;
        }
    };
    server.close_with(closing, tidy);
    while let Err(panic) = guarded(|| server.main_loop()) {
        server.report_panic(&panic);
    }
    server.stop();
}

/// A message as it would be sent, without the header.
fn text_of(message: &Message) -> Option<String> {
    let mut framed = Vec::new();
    message.write(&mut framed).ok()?;
    let framed = String::from_utf8(framed).ok()?;
    let (_, text) = framed.split_once("\r\n\r\n")?;
    Some(text.to_owned())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
