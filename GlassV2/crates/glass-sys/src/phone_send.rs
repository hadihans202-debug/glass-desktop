//! One file to a phone on the same Wi-Fi: a web server for one file, one download and a few
//! minutes, started only by the owner's click and only on a network Windows marks Private. It
//! listens on that one address (never on all of them), under a link nobody can guess, and is
//! gone when its [`Server`] is dropped. Plain HTTP. Glass never touches the firewall. Nothing
//! is stored or logged.
use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Networking::{Connectivity::NetworkInformation, HostNameType},
    Win32::{
        Networking::NetworkListManager::*,
        Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
        System::Com::*,
    },
    core::GUID,
};

/// How long the link lives.
const LIFE: Duration = Duration::from_secs(180);
/// A request's whole header, and its size.
const HEADER: Duration = Duration::from_secs(5);
const HEADER_MAX: usize = 4096;
/// A phone that takes nothing for this long is let go.
const STALL: Duration = Duration::from_secs(30);
/// Interface types of a Wi-Fi and a cable adapter (a VPN is neither).
const WIFI: u32 = 71;
const CABLE: u32 = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    /// Windows calls this network public: nothing was opened.
    NotPrivate,
    NoNetwork,
    Failed,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Waiting,
    Sending,
    /// The phone took the whole file and closed the connection.
    Sent,
    /// The time is up.
    Ended,
}
const STATES: [State; 4] = [State::Waiting, State::Sending, State::Sent, State::Ended];

struct Shared {
    state: AtomicU8,
    stop: AtomicBool,
    wake: Box<dyn Fn() + Send + Sync>,
}
impl Shared {
    fn set(&self, state: State) {
        if self.state.swap(state as u8, Ordering::AcqRel) != state as u8 {
            (self.wake)();
        }
    }
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
}
/// No `Debug`: the link and the path are nobody's business.
pub struct Server {
    url: String,
    shared: Arc<Shared>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Server {
    /// Offers `file` for one download. `wake` runs when [`state`](Self::state) changes.
    pub fn start(file: &Path, wake: impl Fn() + Send + 'static) -> Result<Self, Why> {
        // Its own thread, so COM is set up the way the network list wants it.
        let ip = std::thread::spawn(private_address)
            .join()
            .map_err(|_| Why::Failed)??;
        // (`wake` need not be Sync for the caller.)
        let wake = std::sync::Mutex::new(wake);
        let wake = move || {
            if let Ok(wake) = wake.lock() {
                wake()
            }
        };
        Self::at(ip, file, Box::new(wake), LIFE)
    }
    fn at(
        ip: Ipv4Addr,
        file: &Path,
        wake: Box<dyn Fn() + Send + Sync>,
        life: Duration,
    ) -> Result<Self, Why> {
        if !file.is_file() {
            return Err(Why::Failed);
        }
        let name = file
            .file_name()
            .ok_or(Why::Failed)?
            .to_string_lossy()
            .into_owned();
        let secret = secret().ok_or(Why::Failed)?;
        let listener = TcpListener::bind((ip, 0)).map_err(|_| Why::Failed)?;
        listener.set_nonblocking(true).map_err(|_| Why::Failed)?;
        let port = listener.local_addr().map_err(|_| Why::Failed)?.port();
        let url = format!("http://{ip}:{port}/{secret}");
        let shared = Arc::new(Shared {
            state: AtomicU8::new(State::Waiting as u8),
            stop: AtomicBool::new(false),
            wake,
        });
        let offer = Offer {
            path: format!("/{secret}"),
            file: file.into(),
            name,
        };
        let held = shared.clone();
        let worker = crate::named("phone-send", move || {
            serve(&listener, &offer, &held, Instant::now() + life)
        });
        Ok(Self {
            url,
            shared,
            worker: Some(worker),
        })
    }
    /// The link, for the QR code.
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn state(&self) -> State {
        STATES[usize::from(self.shared.state.load(Ordering::Acquire))]
    }
}
impl Drop for Server {
    /// Closes the port and whatever is being sent: the thread is woken and looks at once.
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(w) = self.worker.take() {
            w.thread().unpark();
            let _ = w.join();
        }
    }
}
fn secret() -> Option<String> {
    let mut bytes = [0u8; 16];
    // SAFETY: the Windows system RNG fills the whole fixed-size buffer.
    unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
        .ok()
        .ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The address to listen on: a Wi-Fi (else cable) adapter's, on a network marked Private.
fn private_address() -> Result<Ipv4Addr, Why> {
    // SAFETY: this thread's own COM apartment, left again after every object is dropped.
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED);
        let found = networks().and_then(|nets| Ok((nets, hosts()?)));
        if com.is_ok() {
            CoUninitialize();
        }
        let (nets, hosts) = found.map_err(|_| Why::Failed)?;
        choose(&nets, &hosts)
    }
}
/// Each connected network's adapter, and whether Windows calls it private.
///
/// # Safety
/// COM is initialised on this thread.
unsafe fn networks() -> windows::core::Result<Vec<(GUID, bool)>> {
    // SAFETY: the caller's contract; plain reads of the network list.
    unsafe {
        let list: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
        let all = list.GetNetworkConnections()?;
        let mut out = vec![];
        loop {
            let (mut one, mut got) = ([None], 0);
            all.Next(&mut one, Some(&mut got))?;
            let Some(c) = one[0].take().filter(|_| got == 1) else {
                return Ok(out);
            };
            let private = c.GetNetwork()?.GetCategory()? == NLM_NETWORK_CATEGORY_PRIVATE;
            out.push((c.GetAdapterId()?, private));
        }
    }
}
/// Each IPv4 address with its adapter and the adapter's type.
fn hosts() -> windows::core::Result<Vec<(GUID, u32, Ipv4Addr)>> {
    let mut out = vec![];
    for host in NetworkInformation::GetHostNames()? {
        if host.Type()? != HostNameType::Ipv4 {
            continue;
        }
        let Ok(adapter) = host.IPInformation().and_then(|i| i.NetworkAdapter()) else {
            continue;
        };
        if let Ok(ip) = host.CanonicalName()?.to_string_lossy().parse() {
            out.push((
                adapter.NetworkAdapterId()?,
                adapter.IanaInterfaceType()?,
                ip,
            ));
        }
    }
    Ok(out)
}
fn choose(nets: &[(GUID, bool)], hosts: &[(GUID, u32, Ipv4Addr)]) -> Result<Ipv4Addr, Why> {
    let mut why = Why::NoNetwork;
    for kind in [WIFI, CABLE] {
        for (adapter, _, ip) in hosts.iter().filter(|h| h.1 == kind && h.2.is_private()) {
            match nets.iter().find(|n| n.0 == *adapter) {
                Some((_, true)) => return Ok(*ip),
                Some(_) => why = Why::NotPrivate,
                None => {}
            }
        }
    }
    Err(why)
}

struct Offer {
    path: String,
    file: PathBuf,
    name: String,
}
fn serve(listener: &TcpListener, offer: &Offer, shared: &Shared, end: Instant) {
    // The first phone that shows the right link is the only one from then on.
    let mut phone = None;
    while !shared.stopped() && Instant::now() < end {
        match listener.accept() {
            Ok((stream, peer)) if stream.set_nonblocking(true).is_ok() => {
                if answer(stream, peer.ip(), &mut phone, offer, shared) {
                    return shared.set(State::Sent);
                }
                shared.set(State::Waiting);
            }
            _ => std::thread::park_timeout(Duration::from_millis(100)),
        }
    }
    shared.set(State::Ended);
}
/// Retries `io` on a non-blocking socket until it moves, `limit` passes or the server stops.
fn patiently(
    shared: &Shared,
    limit: Instant,
    mut io: impl FnMut() -> std::io::Result<usize>,
) -> Option<usize> {
    while !shared.stopped() && Instant::now() < limit {
        match io() {
            Ok(n) => return Some(n),
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => return None,
        }
    }
    None
}
fn send(mut to: &TcpStream, mut bytes: &[u8], shared: &Shared) -> Option<()> {
    while !bytes.is_empty() {
        let n = patiently(shared, Instant::now() + STALL, || to.write(bytes))?;
        if n == 0 {
            return None;
        }
        bytes = &bytes[n..];
    }
    Some(())
}
/// The request's first line, once its whole header arrived in time.
fn request(mut from: &TcpStream, shared: &Shared) -> Option<String> {
    let limit = Instant::now() + HEADER;
    let (mut all, mut buf) = (Vec::new(), [0; 1024]);
    while !all.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = patiently(shared, limit, || from.read(&mut buf))?;
        if n == 0 || all.len() + n > HEADER_MAX {
            return None;
        }
        all.extend_from_slice(&buf[..n]);
    }
    let first = all.split(|b| *b == b'\r').next()?;
    String::from_utf8(first.to_vec()).ok()
}
/// The header that makes a browser save the file under its own name.
fn header(name: &str, length: u64) -> String {
    let plain: String = name
        .chars()
        .map(|c| match c {
            '"' | '\\' => '_',
            ' '..='~' => c,
            _ => '_',
        })
        .collect();
    let exact: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {length}\r\n\
         Content-Disposition: attachment; filename=\"{plain}\"; filename*=UTF-8''{exact}\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n"
    )
}
/// One connection; true once the phone has the whole file.
fn answer(
    stream: TcpStream,
    peer: IpAddr,
    phone: &mut Option<IpAddr>,
    offer: &Offer,
    shared: &Shared,
) -> bool {
    let Some(line) = request(&stream, shared) else {
        return false;
    };
    let mut parts = line.split(' ');
    let (method, path) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    );
    let right = ["GET", "HEAD"].contains(&method)
        && path == offer.path
        && *phone.get_or_insert_with(|| peer) == peer;
    let file = right
        .then(|| File::open(&offer.file).ok())
        .flatten()
        .and_then(|f| Some((f.metadata().ok()?.len(), f)));
    let Some((length, mut file)) = file else {
        let no = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let _ = send(&stream, no, shared);
        return false;
    };
    if send(&stream, header(&offer.name, length).as_bytes(), shared).is_none() || method == "HEAD" {
        return false;
    }
    shared.set(State::Sending);
    let (mut left, mut buf) = (length, vec![0; 64 * 1024]);
    while left > 0 {
        let Ok(n @ 1..) = file.read(&mut buf) else {
            return false;
        };
        let n = n.min(usize::try_from(left).unwrap_or(usize::MAX));
        if send(&stream, &buf[..n], shared).is_none() {
            return false;
        }
        left -= n as u64;
    }
    // Written is not received: wait for the phone to close cleanly (a reset is a failure).
    if stream.shutdown(Shutdown::Write).is_err() {
        return false;
    }
    let limit = Instant::now() + STALL;
    loop {
        match patiently(shared, limit, || (&stream).read(&mut buf)) {
            Some(0) => return true,
            Some(_) => {}
            None => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HERE: Ipv4Addr = Ipv4Addr::LOCALHOST;

    fn file(tag: &str, name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("glass-phone-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp");
        let path = dir.join(name);
        std::fs::write(&path, bytes).expect("written");
        path
    }
    fn server(file: &Path, life: Duration) -> Server {
        Server::at(HERE, file, Box::new(|| {}), life).expect("server")
    }
    fn parts(url: &str) -> (&str, &str) {
        let rest = url.strip_prefix("http://").expect("http");
        rest.split_at(rest.find('/').expect("path"))
    }
    fn get(url: &str, method: &str, path: &str) -> Option<Vec<u8>> {
        let mut s = TcpStream::connect(parts(url).0).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        write!(s, "{method} {path} HTTP/1.1\r\nHost: x\r\n\r\n").ok()?;
        let mut all = Vec::new();
        s.read_to_end(&mut all).ok()?;
        Some(all)
    }
    fn until(server: &Server, state: State) -> bool {
        let start = Instant::now();
        while server.state() != state && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        server.state() == state
    }
    #[test]
    fn one_download_under_one_link() {
        let bytes: Vec<u8> = (0..200_000u32).map(|i| i as u8).collect();
        let path = file("one", "my \u{e9} file.bin", &bytes);
        let s = server(&path, LIFE);
        let (url, secret) = (s.url().to_owned(), parts(s.url()).1.to_owned());
        assert!(secret.len() == 33 && secret[1..].bytes().all(|b| b.is_ascii_hexdigit()));
        let no = get(&url, "GET", "/nothing").expect("answered");
        assert!(no.starts_with(b"HTTP/1.1 404"));
        let head = get(&url, "HEAD", &secret).expect("answered");
        assert!(head.starts_with(b"HTTP/1.1 200") && head.ends_with(b"\r\n\r\n"));
        let posted = get(&url, "POST", &secret).expect("answered");
        assert!(posted.starts_with(b"HTTP/1.1 404"));
        assert_eq!(s.state(), State::Waiting, "none of these used the link");
        let got = get(&url, "GET", &secret).expect("answered");
        let split = got.windows(4).position(|w| w == b"\r\n\r\n").expect("end") + 4;
        let text = String::from_utf8_lossy(&got[..split]);
        assert!(
            text.contains(
                "Content-Disposition: attachment; filename=\"my _ file.bin\"; \
                 filename*=UTF-8''my%20%C3%A9%20file.bin"
            ),
            "{text}"
        );
        assert!(text.contains("Content-Length: 200000\r\n"));
        assert_eq!(&got[split..], &bytes[..]);
        assert!(until(&s, State::Sent));
        assert!(get(&url, "GET", &secret).is_none(), "closed");
        assert!(header("a\"\r\nX: y", 1).contains("filename=\"a___X: y\""));
    }
    #[test]
    fn slow_huge_and_late_requests_get_nothing() {
        let path = file("late", "a.txt", b"hello");
        let s = server(&path, Duration::from_millis(600));
        let url = s.url().to_owned();
        let secret = parts(&url).1;
        let mut huge = TcpStream::connect(parts(&url).0).expect("open");
        huge.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let _ = huge.write_all(&[b'x'; HEADER_MAX + 1024]);
        let mut back = Vec::new();
        let _ = huge.read_to_end(&mut back);
        assert!(back.is_empty());
        assert!(until(&s, State::Ended));
        std::thread::sleep(Duration::from_millis(50));
        assert!(get(&url, "GET", secret).is_none(), "the port is closed");
        assert!(Server::at(HERE, path.parent().expect("dir"), Box::new(|| {}), LIFE).is_err());
    }
    #[test]
    fn cancel_stops_a_transfer_and_an_unread_one_is_not_sent() {
        let path = file("cancel", "big.bin", &vec![7; 32 << 20]);
        let s = server(&path, LIFE);
        let (host, secret) = parts(s.url());
        let mut phone = TcpStream::connect(host).expect("open");
        write!(phone, "GET {secret} HTTP/1.1\r\n\r\n").expect("asked");
        assert!(until(&s, State::Sending));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(s.state(), State::Sending, "not sent while unread");
        let start = Instant::now();
        drop(s);
        assert!(start.elapsed() < Duration::from_secs(1));
        phone.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let mut all = Vec::new();
        let _ = phone.read_to_end(&mut all);
        assert!(all.len() < 32 << 20, "cut off");
        let _ = std::fs::remove_file(path);
    }
    #[test]
    fn only_a_private_wifi_or_cable_network() {
        let id = |n: u128| GUID::from_u128(n);
        let ip = |n| Ipv4Addr::new(192, 168, 1, n);
        let wifi = (id(1), WIFI, ip(2));
        let cable = (id(2), CABLE, ip(3));
        let vpn = (id(3), 53, ip(4));
        let both = [cable, wifi, vpn];
        assert_eq!(choose(&[(id(1), true), (id(2), true)], &both), Ok(ip(2)));
        assert_eq!(choose(&[(id(1), false), (id(2), true)], &both), Ok(ip(3)));
        assert_eq!(choose(&[(id(1), false)], &both), Err(Why::NotPrivate));
        assert_eq!(choose(&[(id(3), true)], &both), Err(Why::NoNetwork));
        assert_eq!(choose(&[], &[]), Err(Why::NoNetwork));
        let public = (id(1), WIFI, Ipv4Addr::new(8, 8, 8, 8));
        assert_eq!(choose(&[(id(1), true)], &[public]), Err(Why::NoNetwork));
    }
}
