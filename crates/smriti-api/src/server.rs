//! The server: the listener on a unix socket or loopback TCP, one short-lived thread per
//! connection (at most `CONNECTIONS_MAX` at once), and the worker that owns the engine.
//!
//! A blocking server on the standard library, not an async runtime: the engine is driven by
//! one thread anyway, connections are few and local, and each request is one exchange. This
//! keeps the dependencies to serde and the behaviour easy to follow.

use std::fs;
use std::io::{self, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::config::{ApiConfig, Listen, StartError};
use crate::error::{ApiError, Code};
use crate::events::EventLog;
use crate::holds::HoldBook;
use crate::http::{read_request, write_response};
use crate::jobs::JobTable;
use crate::keys::KeyStore;
use crate::live_config::LiveConfig;
use crate::routes::{answer, error_response};
use crate::token::Token;
use crate::worker::{self, Msg, Shared};

/// Connections served at once; more are answered `busy`.
const CONNECTIONS_MAX: usize = 64;
/// How long the listener sleeps when no connection waits.
const ACCEPT_PAUSE: Duration = Duration::from_millis(10);
/// How long a connection may take to send its request.
const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Where the server listens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listening {
    /// A unix socket.
    Unix(PathBuf),
    /// A loopback address.
    Loopback(SocketAddr),
}

/// One accepted connection.
trait Connection: Read + Write + Send {
    /// Makes the connection blocking with a read timeout.
    fn prepare(&self) -> io::Result<()>;
}

impl Connection for TcpStream {
    fn prepare(&self) -> io::Result<()> {
        self.set_nonblocking(false)?;
        self.set_read_timeout(Some(READ_TIMEOUT))
    }
}

#[cfg(unix)]
impl Connection for std::os::unix::net::UnixStream {
    fn prepare(&self) -> io::Result<()> {
        self.set_nonblocking(false)?;
        self.set_read_timeout(Some(READ_TIMEOUT))
    }
}

/// The bound listener.
enum Listener {
    Tcp(TcpListener),
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixListener),
}

impl Listener {
    /// The next waiting connection, if any.
    fn accept(&self) -> io::Result<Box<dyn Connection>> {
        match self {
            Listener::Tcp(listener) => Ok(Box::new(listener.accept()?.0)),
            #[cfg(unix)]
            Listener::Unix(listener) => Ok(Box::new(listener.accept()?.0)),
        }
    }
}

/// A running control API.
pub struct Server {
    shared: Arc<Shared>,
    sender: Sender<Msg>,
    listening: Listening,
    worker: JoinHandle<()>,
    acceptor: JoinHandle<()>,
}

impl Server {
    /// Reads the token, opens the API's files and the engine, binds the listener, and serves.
    pub fn start(config: ApiConfig) -> Result<Server, StartError> {
        let token = Token::read(&config.token_file)?;
        let folder = config.api_folder();
        fs::create_dir_all(&folder).map_err(StartError::files("create the API folder"))?;
        let shared = Arc::new(Shared {
            token,
            events: EventLog::open(&folder.join("events.jsonl"), config.events_kept)
                .map_err(StartError::files("open the events"))?,
            keys: KeyStore::open(&folder.join("keys.jsonl"), config.keys_kept)
                .map_err(StartError::files("open the kept answers"))?,
            jobs: Mutex::new(
                JobTable::open(&folder.join("jobs.json"))
                    .map_err(StartError::files("open the jobs"))?,
            ),
            live: Mutex::new(
                LiveConfig::open(&folder.join("config.jsonl"), config.engine.clone())
                    .map_err(StartError::files("open the configuration journal"))?,
            ),
            holds: Mutex::new(
                HoldBook::open(&folder.join("holds.json"))
                    .map_err(StartError::files("open the holds"))?,
            ),
            stopping: std::sync::atomic::AtomicBool::new(false),
            config,
        });
        let (sender, worker) = worker::spawn(Arc::clone(&shared))?;
        let (listener, listening) = bind(&shared.config)?;
        let acceptor = spawn_acceptor(listener, Arc::clone(&shared), sender.clone())?;
        Ok(Server {
            shared,
            sender,
            listening,
            worker,
            acceptor,
        })
    }

    /// Where it listens.
    pub fn listening(&self) -> &Listening {
        &self.listening
    }

    /// Stops listening, lets the worker finish the item in hand, closes the engine.
    pub fn stop(self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        let _sent = self.sender.send(Msg::Stop);
        let _joined = self.acceptor.join();
        let _joined = self.worker.join();
        if let Listening::Unix(path) = &self.listening {
            let _removed = fs::remove_file(path);
        }
    }
}

/// Binds the listener: a unix socket made `0600`, or loopback TCP with its address written to
/// `<home>/api.address`.
fn bind(config: &ApiConfig) -> Result<(Listener, Listening), StartError> {
    match &config.listen {
        Listen::Loopback(port) => {
            let listener =
                TcpListener::bind((Ipv4Addr::LOCALHOST, *port)).map_err(StartError::Listen)?;
            listener.set_nonblocking(true).map_err(StartError::Listen)?;
            let address = listener.local_addr().map_err(StartError::Listen)?;
            let file = config.engine.home.join("api.address");
            fs::write(&file, format!("{address}\n"))
                .map_err(StartError::files("write api.address"))?;
            Ok((Listener::Tcp(listener), Listening::Loopback(address)))
        }
        Listen::Unix(path) => bind_unix(path),
    }
}

#[cfg(unix)]
fn bind_unix(path: &std::path::Path) -> Result<(Listener, Listening), StartError> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    if path.exists() {
        if UnixStream::connect(path).is_ok() {
            let error = io::Error::new(io::ErrorKind::AddrInUse, "another daemon listens there");
            return Err(StartError::Listen(error));
        }
        fs::remove_file(path).map_err(StartError::Listen)?;
    }
    let listener = UnixListener::bind(path).map_err(StartError::Listen)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(StartError::Listen)?;
    listener.set_nonblocking(true).map_err(StartError::Listen)?;
    Ok((
        Listener::Unix(listener),
        Listening::Unix(path.to_path_buf()),
    ))
}

#[cfg(not(unix))]
fn bind_unix(_path: &std::path::Path) -> Result<(Listener, Listening), StartError> {
    let error = io::Error::new(
        io::ErrorKind::Unsupported,
        "unix sockets need a unix system",
    );
    Err(StartError::Listen(error))
}

/// Accepts connections until the API stops.
fn spawn_acceptor(
    listener: Listener,
    shared: Arc<Shared>,
    sender: Sender<Msg>,
) -> Result<JoinHandle<()>, StartError> {
    let active = Arc::new(AtomicUsize::new(0));
    thread::Builder::new()
        .name("smriti-api-accept".to_owned())
        .spawn(move || {
            while !shared.stopping.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok(connection) => serve_later(connection, &shared, &sender, &active),
                    Err(_) => thread::sleep(ACCEPT_PAUSE),
                }
            }
        })
        .map_err(StartError::files("start the listener"))
}

/// Serves one connection in its own thread, or answers `busy` when too many are open.
fn serve_later(
    mut connection: Box<dyn Connection>,
    shared: &Arc<Shared>,
    sender: &Sender<Msg>,
    active: &Arc<AtomicUsize>,
) {
    if active.fetch_add(1, Ordering::SeqCst) >= CONNECTIONS_MAX {
        let _gone = active.fetch_sub(1, Ordering::SeqCst);
        let busy = ApiError::new(Code::Busy, "too many connections");
        let _written = connection
            .prepare()
            .and_then(|()| write_response(&mut connection, &error_response(&busy)));
        return;
    }
    let (shared, sender, held) = (Arc::clone(shared), sender.clone(), Arc::clone(active));
    let spawned = thread::Builder::new()
        .name("smriti-api-conn".to_owned())
        .spawn(move || {
            serve(connection, &shared, &sender);
            let _gone = held.fetch_sub(1, Ordering::SeqCst);
        });
    if spawned.is_err() {
        let _gone = active.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Reads one request, answers it, closes.
fn serve(mut connection: Box<dyn Connection>, shared: &Arc<Shared>, sender: &Sender<Msg>) {
    if connection.prepare().is_err() {
        return;
    }
    let response = {
        let mut reader = BufReader::new(&mut connection);
        match read_request(&mut reader) {
            Ok(Some(request)) if request.path == crate::upload::UPLOAD_PATH => {
                crate::upload::response(shared, sender, &request)
            }
            Ok(Some(request)) => answer(shared, sender, &request),
            Ok(None) => return,
            Err(error) => error_response(&error),
        }
    };
    let _written = write_response(&mut connection, &response);
}
