use rust_embed::RustEmbed;
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Component, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

#[derive(RustEmbed)]
#[folder = "foliate-js/"]
struct FoliateAssets;

const WORKER_COUNT: usize = 8;
const STREAM_BUF_SIZE: usize = 64 * 1024;
const READER_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline' blob: data:; img-src 'self' blob: data:; font-src 'self' blob: data:; media-src 'self' blob: data:; connect-src 'self' blob:; frame-src 'self' blob:; child-src 'self' blob:; object-src 'none'; base-uri 'self' blob:; form-action 'none'";

struct RegisteredBook {
    file_path: PathBuf,
    mime_type: &'static str,
    session: String,
}

struct SharedServer {
    address: SocketAddr,
    books: Arc<RwLock<HashMap<String, RegisteredBook>>>,
    next_token: AtomicU64,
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
        "Referrer-Policy: no-referrer\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n"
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
        "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {len}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n"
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
    books: &RwLock<HashMap<String, RegisteredBook>>,
) -> std::io::Result<()> {
    let mut request = [0u8; 8192];
    let length = reader.read(&mut request)?;
    if length == 0 {
        return Ok(());
    }
    let first_line = String::from_utf8_lossy(&request[..length]);
    let path = first_line
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/");

    if path == "/reader.js" {
        return write_bytes_response(
            writer,
            "200 OK",
            "text/javascript; charset=utf-8",
            Some("public, max-age=3600"),
            None,
            include_bytes!("reader.js"),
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
                return write_bytes_response(writer, "404 Not Found", "text/plain", None, None, b"");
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
    books: &RwLock<HashMap<String, RegisteredBook>>,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut reader = stream.try_clone()?;
    serve_io(&mut reader, &mut stream, books)
}

fn shared_server() -> &'static SharedServer {
    SHARED_SERVER.get_or_init(|| {
        let listener = TcpListener::bind("127.0.0.1:0").expect("无法启动本地阅读页服务器");
        let address = listener.local_addr().expect("无法获取本地端口");
        let books: Arc<RwLock<HashMap<String, RegisteredBook>>> =
            Arc::new(RwLock::new(HashMap::new()));
        let (tx, rx) = mpsc::channel::<TcpStream>();
        let rx = Arc::new(Mutex::new(rx));

        for _ in 0..WORKER_COUNT {
            let worker_rx = rx.clone();
            let worker_books = books.clone();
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
                    if let Err(error) = serve(stream, &worker_books) {
                        if !matches!(
                            error.kind(),
                            std::io::ErrorKind::BrokenPipe
                                | std::io::ErrorKind::ConnectionReset
                                | std::io::ErrorKind::UnexpectedEof
                        ) {
                            eprintln!("资源请求失败：{error}");
                        }
                    }
                }
            });
        }

        thread::spawn(move || {
            for incoming in listener.incoming() {
                match incoming {
                    Ok(stream) => {
                        if tx.send(stream).is_err() {
                            break;
                        }
                    }
                    Err(error) => eprintln!("本地连接失败：{error}"),
                }
            }
        });

        SharedServer {
            address,
            books,
            next_token: AtomicU64::new(1),
        }
    })
}

pub fn start_server(
    file_path: PathBuf,
    mime_type: &'static str,
    session: String,
) -> ReaderServer {
    let server = shared_server();
    let seq = server.next_token.fetch_add(1, Ordering::Relaxed);
    let token = format!("b{seq}");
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
    use super::{FoliateAssets, ReaderServer, RegisteredBook, serve_io};
    use std::{
        collections::HashMap,
        fs,
        io::Cursor,
        sync::{Arc, RwLock},
    };

    fn simulate_get(path: &str, books: &RwLock<HashMap<String, RegisteredBook>>) -> String {
        let raw = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        let mut reader = Cursor::new(raw.into_bytes());
        let mut writer = Vec::new();
        serve_io(&mut reader, &mut writer, books).unwrap();
        String::from_utf8(writer).unwrap()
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
    fn shared_server_streams_books_and_cleans_up_on_drop() {
        let book_path =
            std::env::temp_dir().join(format!("verso-srv-{}.epub", uuid::Uuid::new_v4()));
        fs::write(&book_path, b"streamed-book-payload").unwrap();

        let books = Arc::new(RwLock::new(HashMap::new()));
        books.write().unwrap().insert(
            "b1".to_owned(),
            RegisteredBook {
                file_path: book_path.clone(),
                mime_type: "application/epub+zip",
                session: r#"{"title":"Demo"}"#.to_owned(),
            },
        );
        let handle = ReaderServer {
            url: "http://127.0.0.1:1/w/b1/".to_owned(),
            origin: "http://127.0.0.1:1/".to_owned(),
            token: "b1".to_owned(),
            books: books.clone(),
        };

        let html = simulate_get("/w/b1/", &books);
        assert!(html.starts_with("HTTP/1.1 200 OK"));
        assert!(html.contains("<title>Verso</title>"));
        assert!(html.contains(r#"<script type="module" src="/reader.js"></script>"#));
        assert!(html.contains("Content-Security-Policy: default-src 'none'; script-src 'self';"));
        assert!(html.contains("Referrer-Policy: no-referrer"));

        let reader_js = simulate_get("/reader.js", &books);
        assert!(reader_js.starts_with("HTTP/1.1 200 OK"));
        assert!(reader_js.contains("Content-Type: text/javascript; charset=utf-8"));
        assert!(reader_js.contains("Cache-Control: public, max-age=3600"));
        assert!(reader_js.contains("event.detail?.isScript"));

        let session = simulate_get("/w/b1/session.json", &books);
        assert!(session.starts_with("HTTP/1.1 200 OK"));
        assert!(session.ends_with(r#"{"title":"Demo"}"#));

        let book = simulate_get("/w/b1/book", &books);
        assert!(book.starts_with("HTTP/1.1 200 OK"));
        assert!(book.ends_with("streamed-book-payload"));

        let asset = simulate_get("/foliate-js/view.js", &books);
        assert!(asset.starts_with("HTTP/1.1 200 OK"));
        assert!(asset.contains("Cache-Control: public, max-age=3600"));

        let forbidden = simulate_get("/foliate-js/../Cargo.toml", &books);
        assert!(forbidden.starts_with("HTTP/1.1 403 Forbidden"));

        drop(handle);
        let after_drop = simulate_get("/w/b1/book", &books);
        assert!(after_drop.starts_with("HTTP/1.1 404 Not Found"));

        let _ = fs::remove_file(&book_path);
    }
}
