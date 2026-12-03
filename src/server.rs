use rust_embed::RustEmbed;
use std::{
    collections::HashMap,
    fmt::Write as _,
    fs::File,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Component, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        mpsc::{self, TrySendError},
    },
    thread,
    time::Duration,
};

#[derive(RustEmbed)]
#[folder = "foliate-js/"]
struct FoliateAssets;

const WORKER_COUNT: usize = 8;
const MAX_QUEUED_CONNECTIONS: usize = 64;
const STREAM_BUF_SIZE: usize = 64 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const READER_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline' blob: data:; img-src 'self' blob: data:; font-src 'self' blob: data:; media-src 'self' blob: data:; connect-src 'self' blob:; frame-src 'self' blob:; child-src 'self' blob:; object-src 'none'; base-uri 'self' blob:; form-action 'none'";

struct RegisteredBook {
    file_path: PathBuf,
    mime_type: &'static str,
    session: String,
}

struct SharedServer {
    address: SocketAddr,
    books: Arc<RwLock<HashMap<String, RegisteredBook>>>,
}

static SHARED_SERVER: OnceLock<SharedServer> = OnceLock::new();

pub struct ReaderServer {
    pub url: String,
    pub origin: String,
    token: String,
    books: Arc<RwLock<HashMap<String, RegisteredBook>>>,
}

impl Drop for ReaderServer {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.books.write() {
            guard.remove(&self.token);
        }
    }
}

fn generate_random_token() -> String {
    let mut bytes = [0u8; 16];
    let mut rng = File::open("/dev/urandom").expect("无法打开系统随机源 /dev/urandom");
    rng.read_exact(&mut bytes).expect("无法读取加密随机数");
    let mut token = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut token, "{b:02x}");
    }
    token
}

fn write_bytes_response<W: Write>(
    stream: &mut W,
    status: &str,
    mime: &str,
    cache_control: Option<&str>,
    csp: Option<&str>,
    body: &[u8],
) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n",
        body.len()
    )?;
    if let Some(cache) = cache_control {
        write!(stream, "Cache-Control: {cache}\r\n")?;
    }
    if let Some(policy) = csp {
        write!(stream, "Content-Security-Policy: {policy}\r\n")?;
    }
    write!(
        stream,
        "Cross-Origin-Resource-Policy: same-origin\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n"
    )?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    Ok(())
}

fn stream_file_response<W: Write>(
    stream: &mut W,
    file_path: &PathBuf,
    mime: &str,
) -> std::io::Result<()> {
    let mut file = match File::open(file_path) {
        Ok(file) => file,
        Err(_) => {
            return write_bytes_response(stream, "404 Not Found", "text/plain", None, None, b"");
        }
    };
    let len = file.metadata()?.len();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {len}\r\nCache-Control: no-store\r\nCross-Origin-Resource-Policy: same-origin\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n"
    )?;
    let mut buf = [0u8; STREAM_BUF_SIZE];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n])?;
    }
    Ok(())
}

fn serve_io<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    expected_host: &str,
    books: &RwLock<HashMap<String, RegisteredBook>>,
) -> std::io::Result<()> {
    let mut request = [0u8; 8192];
    let length = reader.read(&mut request)?;
    if length == 0 {
        return Ok(());
    }
    let raw = String::from_utf8_lossy(&request[..length]);
    let mut lines = raw.lines();
    let Some(request_line) = lines.next() else {
        return write_bytes_response(writer, "400 Bad Request", "text/plain", None, None, b"");
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    if method != "GET" {
        return write_bytes_response(
            writer,
            "405 Method Not Allowed",
            "text/plain",
            None,
            None,
            b"",
        );
    }
    let path = parts.next().unwrap_or("/").split('?').next().unwrap_or("/");

    let mut host: Option<&str> = None;
    let mut origin: Option<&str> = None;
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim();
            let value = value.trim();
            if name.eq_ignore_ascii_case("host") {
                host = Some(value);
            } else if name.eq_ignore_ascii_case("origin") {
                origin = Some(value);
            }
        }
    }

    if !host.is_some_and(|h| h.eq_ignore_ascii_case(expected_host)) {
        return write_bytes_response(writer, "403 Forbidden", "text/plain", None, None, b"");
    }
    if let Some(origin) = origin {
        let expected_origin = format!("http://{expected_host}");
        if !origin.eq_ignore_ascii_case(&expected_origin) {
            return write_bytes_response(writer, "403 Forbidden", "text/plain", None, None, b"");
        }
    }

    if path == "/ui-tokens.css" {
        return write_bytes_response(
            writer,
            "200 OK",
            "text/css; charset=utf-8",
            Some("public, max-age=3600"),
            None,
            crate::ui::css_tokens().as_bytes(),
        );
    }
    if path == "/reader.css" {
        return write_bytes_response(
            writer,
            "200 OK",
            "text/css; charset=utf-8",
            Some("public, max-age=3600"),
            None,
            include_bytes!("reader.css"),
        );
    }
    if path == "/reader-controls.mjs" {
        return write_bytes_response(
            writer,
            "200 OK",
            "text/javascript; charset=utf-8",
            Some("public, max-age=3600"),
            None,
            include_bytes!("reader-controls.mjs"),
        );
    }
    if path == "/reader-settings.mjs" {
        return write_bytes_response(
            writer,
            "200 OK",
            "text/javascript; charset=utf-8",
            Some("public, max-age=3600"),
            None,
            include_bytes!("reader-settings.mjs"),
        );
    }
    if path == "/reader-typography.mjs" {
        return write_bytes_response(
            writer,
            "200 OK",
            "text/javascript; charset=utf-8",
            Some("public, max-age=3600"),
            None,
            include_bytes!("reader-typography.mjs"),
        );
    }

    if path == "/reader.mjs" {
        return write_bytes_response(
            writer,
            "200 OK",
            "text/javascript; charset=utf-8",
            Some("public, max-age=3600"),
            None,
            include_bytes!("reader.mjs"),
        );
    }

    if let Some(relative) = path.strip_prefix("/foliate-js/") {
        let relative = PathBuf::from(relative);
        if relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        {
            match relative.to_str().and_then(FoliateAssets::get) {
                Some(asset) => {
                    let mime = match relative.extension().and_then(|ext| ext.to_str()) {
                        Some("js") => "text/javascript; charset=utf-8",
                        Some("css") => "text/css; charset=utf-8",
                        Some("svg") => "image/svg+xml",
                        Some("html") => "text/html; charset=utf-8",
                        _ => "application/octet-stream",
                    };
                    return write_bytes_response(
                        writer,
                        "200 OK",
                        mime,
                        Some("public, max-age=3600"),
                        None,
                        asset.data.as_ref(),
                    );
                }
                None => {
                    return write_bytes_response(
                        writer,
                        "404 Not Found",
                        "text/plain",
                        None,
                        None,
                        b"",
                    );
                }
            }
        } else {
            return write_bytes_response(writer, "403 Forbidden", "text/plain", None, None, b"");
        }
    }

    if let Some(rest) = path.strip_prefix("/w/") {
        let (token, sub) = match rest.split_once('/') {
            Some((token, sub)) => (token, sub),
            None => (rest, ""),
        };
        if !token.is_empty() {
            if sub.is_empty() {
                let exists = books.read().is_ok_and(|guard| guard.contains_key(token));
                if exists {
                    return write_bytes_response(
                        writer,
                        "200 OK",
                        "text/html; charset=utf-8",
                        Some("no-store"),
                        Some(READER_CSP),
                        include_bytes!("reader.html"),
                    );
                }
                return write_bytes_response(
                    writer,
                    "404 Not Found",
                    "text/plain",
                    None,
                    None,
                    b"",
                );
            } else if sub == "session.json" {
                let session = books
                    .read()
                    .ok()
                    .and_then(|guard| guard.get(token).map(|b| b.session.clone()));
                return match session {
                    Some(session) => write_bytes_response(
                        writer,
                        "200 OK",
                        "application/json",
                        Some("no-store"),
                        None,
                        session.as_bytes(),
                    ),
                    None => {
                        write_bytes_response(writer, "404 Not Found", "text/plain", None, None, b"")
                    }
                };
            } else if sub == "book" || sub == "book.epub" {
                let target = books
                    .read()
                    .ok()
                    .and_then(|guard| guard.get(token).map(|b| (b.file_path.clone(), b.mime_type)));
                return match target {
                    Some((file_path, mime)) => stream_file_response(writer, &file_path, mime),
                    None => {
                        write_bytes_response(writer, "404 Not Found", "text/plain", None, None, b"")
                    }
                };
            }
        }
    }

    write_bytes_response(writer, "404 Not Found", "text/plain", None, None, b"")
}

fn serve(
    mut stream: TcpStream,
    expected_host: &str,
    books: &RwLock<HashMap<String, RegisteredBook>>,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let mut reader = stream.try_clone()?;
    serve_io(&mut reader, &mut stream, expected_host, books)
}

fn shared_server() -> &'static SharedServer {
    SHARED_SERVER.get_or_init(|| {
        let listener = TcpListener::bind("127.0.0.1:0").expect("无法启动本地阅读页服务器");
        let address = listener.local_addr().expect("无法获取本地端口");
        let expected_host: Arc<str> = Arc::from(address.to_string());
        let books: Arc<RwLock<HashMap<String, RegisteredBook>>> =
            Arc::new(RwLock::new(HashMap::new()));
        let (tx, rx) = mpsc::sync_channel::<TcpStream>(MAX_QUEUED_CONNECTIONS);
        let rx = Arc::new(Mutex::new(rx));

        for _ in 0..WORKER_COUNT {
            let worker_rx = rx.clone();
            let worker_books = books.clone();
            let worker_host = expected_host.clone();
            thread::spawn(move || {
                loop {
                    let stream = {
                        let Ok(guard) = worker_rx.lock() else {
                            break;
                        };
                        match guard.recv() {
                            Ok(stream) => stream,
                            Err(_) => break,
                        }
                    };
                    if let Err(error) = serve(stream, &worker_host, &worker_books)
                        && !matches!(
                            error.kind(),
                            std::io::ErrorKind::BrokenPipe
                                | std::io::ErrorKind::ConnectionReset
                                | std::io::ErrorKind::UnexpectedEof
                                | std::io::ErrorKind::TimedOut
                                | std::io::ErrorKind::WouldBlock
                        )
                    {
                        eprintln!("资源请求失败：{error}");
                    }
                }
            });
        }

        thread::spawn(move || {
            for incoming in listener.incoming() {
                match incoming {
                    Ok(stream) => match tx.try_send(stream) {
                        Ok(()) => {}
                        Err(TrySendError::Full(mut stream)) => {
                            let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
                            let _ = write_bytes_response(
                                &mut stream,
                                "503 Service Unavailable",
                                "text/plain",
                                None,
                                None,
                                b"",
                            );
                        }
                        Err(TrySendError::Disconnected(_)) => break,
                    },
                    Err(error) => eprintln!("本地连接失败：{error}"),
                }
            }
        });

        SharedServer { address, books }
    })
}

pub fn start_server(file_path: PathBuf, mime_type: &'static str, session: String) -> ReaderServer {
    let server = shared_server();
    let token = generate_random_token();
    if let Ok(mut guard) = server.books.write() {
        guard.insert(
            token.clone(),
            RegisteredBook {
                file_path,
                mime_type,
                session,
            },
        );
    }
    let origin = format!("http://{}/", server.address);
    let url = format!("{origin}w/{token}/");
    #[cfg(debug_assertions)]
    eprintln!("阅读页：{url}");
    ReaderServer {
        url,
        origin,
        token,
        books: server.books.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::{FoliateAssets, ReaderServer, RegisteredBook, generate_random_token, serve_io};
    use std::{
        collections::HashMap,
        fs,
        io::Cursor,
        sync::{Arc, RwLock},
    };

    const TEST_HOST: &str = "127.0.0.1:45678";

    fn simulate_raw(raw: &str, books: &RwLock<HashMap<String, RegisteredBook>>) -> String {
        let mut reader = Cursor::new(raw.as_bytes().to_vec());
        let mut writer = Vec::new();
        serve_io(&mut reader, &mut writer, TEST_HOST, books).unwrap();
        String::from_utf8(writer).unwrap()
    }

    fn simulate_get(path: &str, books: &RwLock<HashMap<String, RegisteredBook>>) -> String {
        let raw = format!("GET {path} HTTP/1.1\r\nHost: {TEST_HOST}\r\nConnection: close\r\n\r\n");
        simulate_raw(&raw, books)
    }

    #[test]
    fn embeds_book_renderers() {
        assert!(FoliateAssets::get("view.js").is_some());
        assert!(FoliateAssets::get("epub.js").is_some());
        assert!(FoliateAssets::get("mobi.js").is_some());
        assert!(FoliateAssets::get("comic-book.js").is_some());
        assert!(FoliateAssets::get("fb2.js").is_some());
        assert!(FoliateAssets::get("vendor/zip.js").is_some());
        assert!(FoliateAssets::get("vendor/fflate.js").is_some());
    }

    #[test]
    fn generates_high_entropy_random_tokens() {
        let t1 = generate_random_token();
        let t2 = generate_random_token();
        assert_eq!(t1.len(), 32);
        assert_eq!(t2.len(), 32);
        assert!(t1.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(t1, t2);
    }

    #[test]
    fn shared_server_streams_books_and_cleans_up_on_drop() {
        let book_path =
            std::env::temp_dir().join(format!("verso-srv-{}.epub", uuid::Uuid::new_v4()));
        fs::write(&book_path, b"streamed-book-payload").unwrap();

        let books = Arc::new(RwLock::new(HashMap::new()));
        let token = generate_random_token();
        books.write().unwrap().insert(
            token.clone(),
            RegisteredBook {
                file_path: book_path.clone(),
                mime_type: "application/epub+zip",
                session: r#"{"title":"Demo"}"#.to_owned(),
            },
        );
        let handle = ReaderServer {
            url: format!("http://{TEST_HOST}/w/{token}/"),
            origin: format!("http://{TEST_HOST}/"),
            token: token.clone(),
            books: books.clone(),
        };

        let html = simulate_get(&format!("/w/{token}/"), &books);
        assert!(html.starts_with("HTTP/1.1 200 OK"));
        assert!(html.contains("<title>Verso</title>"));
        assert!(html.contains(r#"<script type="module" src="/reader.mjs"></script>"#));
        for path in ["/ui-tokens.css", "/reader.css"] {
            let css = simulate_get(path, &books);
            assert!(css.starts_with("HTTP/1.1 200 OK"));
            assert!(css.contains("Content-Type: text/css; charset=utf-8"));
        }
        assert!(simulate_get("/ui-tokens.css", &books).contains("--ui-bg:#ffffff"));
        assert!(html.contains("Content-Security-Policy: default-src 'none'; script-src 'self';"));
        assert!(html.contains("Cross-Origin-Resource-Policy: same-origin"));
        assert!(html.contains("Referrer-Policy: no-referrer"));

        let reader_module = simulate_get("/reader.mjs", &books);
        let controls = simulate_get("/reader-controls.mjs", &books);
        assert!(controls.starts_with("HTTP/1.1 200 OK"));
        assert!(controls.contains("Content-Type: text/javascript; charset=utf-8"));
        assert!(controls.contains("export function createReaderControls"));
        assert!(reader_module.contains("from '/reader-controls.mjs'"));
        let typography = simulate_get("/reader-typography.mjs", &books);
        assert!(typography.starts_with("HTTP/1.1 200 OK"));
        assert!(typography.contains("Content-Type: text/javascript; charset=utf-8"));
        assert!(typography.contains("export function applyTypography"));
        assert!(reader_module.starts_with("HTTP/1.1 200 OK"));
        assert!(reader_module.contains("Content-Type: text/javascript; charset=utf-8"));
        assert!(reader_module.contains("Cache-Control: public, max-age=3600"));
        assert!(reader_module.contains("event.detail?.isScript"));

        let session = simulate_get(&format!("/w/{token}/session.json"), &books);
        assert!(session.starts_with("HTTP/1.1 200 OK"));
        assert!(session.contains("Cross-Origin-Resource-Policy: same-origin"));
        assert!(session.ends_with(r#"{"title":"Demo"}"#));

        let book = simulate_get(&format!("/w/{token}/book"), &books);
        assert!(book.starts_with("HTTP/1.1 200 OK"));
        assert!(book.contains("Cross-Origin-Resource-Policy: same-origin"));
        assert!(book.ends_with("streamed-book-payload"));

        // Reject DNS rebinding / mismatched Host / cross-origin / non-GET requests
        let evil_host = simulate_raw(
            &format!(
                "GET /w/{token}/session.json HTTP/1.1\r\nHost: attacker.example:45678\r\nConnection: close\r\n\r\n"
            ),
            &books,
        );
        assert!(evil_host.starts_with("HTTP/1.1 403 Forbidden"));

        let missing_host = simulate_raw(
            &format!("GET /w/{token}/session.json HTTP/1.1\r\nConnection: close\r\n\r\n"),
            &books,
        );
        assert!(missing_host.starts_with("HTTP/1.1 403 Forbidden"));

        let evil_origin = simulate_raw(
            &format!(
                "GET /w/{token}/session.json HTTP/1.1\r\nHost: {TEST_HOST}\r\nOrigin: https://attacker.example\r\nConnection: close\r\n\r\n"
            ),
            &books,
        );
        assert!(evil_origin.starts_with("HTTP/1.1 403 Forbidden"));

        let post_req = simulate_raw(
            &format!(
                "POST /w/{token}/session.json HTTP/1.1\r\nHost: {TEST_HOST}\r\nConnection: close\r\n\r\n"
            ),
            &books,
        );
        assert!(post_req.starts_with("HTTP/1.1 405 Method Not Allowed"));

        let asset = simulate_get("/foliate-js/view.js", &books);
        assert!(asset.starts_with("HTTP/1.1 200 OK"));
        assert!(asset.contains("Cache-Control: public, max-age=3600"));

        let forbidden = simulate_get("/foliate-js/../Cargo.toml", &books);
        assert!(forbidden.starts_with("HTTP/1.1 403 Forbidden"));

        drop(handle);
        let after_drop = simulate_get(&format!("/w/{token}/book"), &books);
        assert!(after_drop.starts_with("HTTP/1.1 404 Not Found"));

        let _ = fs::remove_file(&book_path);
    }
}
