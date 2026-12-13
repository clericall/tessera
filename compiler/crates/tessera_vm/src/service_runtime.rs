// Shared by the VM and the standalone native runtime. Only depends on std.
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

const HEADER_LIMIT: u64 = 16 * 1024;
const BODY_LIMIT: usize = 1024 * 1024;

struct Request {
    method: Vec<u8>,
    path: Vec<u8>,
    body: Vec<u8>,
}

#[derive(Default)]
struct Server {
    next: i64,
    listeners: HashMap<i64, TcpListener>,
    requests: HashMap<i64, (TcpStream, Request)>,
}

thread_local! {
    static SERVER: RefCell<Server> = RefCell::default();
}

pub fn listen(address: &[u8]) -> i64 {
    let Ok(address) = std::str::from_utf8(address) else {
        return -1;
    };
    let Ok(listener) = TcpListener::bind(address) else {
        return -1;
    };
    SERVER.with_borrow_mut(|server| {
        server.next += 1;
        server.listeners.insert(server.next, listener);
        server.next
    })
}

pub fn addr(id: i64) -> Vec<u8> {
    SERVER.with_borrow(|server| {
        server
            .listeners
            .get(&id)
            .and_then(|listener| listener.local_addr().ok())
            .map(|address| address.to_string().into_bytes())
            .unwrap_or_default()
    })
}

pub fn close(id: i64) -> i64 {
    SERVER.with_borrow_mut(|server| {
        if server.listeners.remove(&id).is_some() {
            0
        } else {
            -1
        }
    })
}

// One HTTP/1.x request per connection. Accept only fixed-length bodies.
fn read_request(reader: &mut impl BufRead) -> Result<Request, u16> {
    let mut headers = reader.by_ref().take(HEADER_LIMIT);
    let mut line = String::new();
    headers.read_line(&mut line).map_err(|_| 400u16)?;
    let mut parts = line.split_ascii_whitespace();
    let method = parts.next().ok_or(400u16)?;
    let target = parts.next().ok_or(400u16)?;
    if !matches!(parts.next(), Some("HTTP/1.1" | "HTTP/1.0"))
        || parts.next().is_some()
        || !method.bytes().all(|b| b.is_ascii_uppercase() || b == b'-')
        || !target.starts_with('/')
    {
        return Err(400);
    }
    let method = method.as_bytes().to_vec();
    let path = target.split('?').next().unwrap().as_bytes().to_vec();
    let mut length = None;
    loop {
        line.clear();
        if headers.limit() == 0 {
            return Err(431);
        }
        if headers.read_line(&mut line).map_err(|_| 400u16)? == 0 {
            return Err(400);
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        let (name, value) = line.split_once(':').ok_or(400u16)?;
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        {
            return Err(400);
        }
        if name.eq_ignore_ascii_case("content-length") {
            let text = value.trim();
            if length.is_some() || !text.bytes().all(|b| b.is_ascii_digit()) {
                return Err(400);
            }
            let n = text.parse::<usize>().map_err(|_| 400u16)?;
            if n > BODY_LIMIT {
                return Err(413);
            }
            length = Some(n);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(400);
        } else if name.eq_ignore_ascii_case("expect") {
            return Err(417);
        }
    }
    let mut body = vec![0; length.unwrap_or(0)];
    reader.read_exact(&mut body).map_err(|_| 400u16)?;
    Ok(Request { method, path, body })
}

fn respond(
    stream: &mut TcpStream,
    code: u16,
    mime: &str,
    body: &[u8],
    head: bool,
) -> io::Result<()> {
    let phrase = match code {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        417 => "Expectation Failed",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Response",
    };
    let body = if matches!(code, 204 | 304) {
        &[][..]
    } else {
        body
    };
    let headers = format!("HTTP/1.1 {code} {phrase}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\
        Connection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
        Content-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\n\
        Referrer-Policy: no-referrer\r\nPermissions-Policy: camera=(), microphone=(), geolocation=()\r\n\r\n", body.len());
    stream.write_all(headers.as_bytes())?;
    if !head {
        stream.write_all(body)?;
    }
    Ok(())
}

pub fn accept(id: i64) -> i64 {
    SERVER.with_borrow_mut(|server| {
        let Some(listener) = server.listeners.get(&id) else {
            return -1;
        };
        loop {
            let (mut stream, _) = match listener.accept() {
                Ok(pair) => pair,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return -1,
            };
            let timeout = Some(Duration::from_secs(5));
            if stream.set_read_timeout(timeout).is_err()
                || stream.set_write_timeout(timeout).is_err()
            {
                continue;
            }
            match read_request(&mut BufReader::new(&stream)) {
                Ok(request) => {
                    server.next += 1;
                    server.requests.insert(server.next, (stream, request));
                    return server.next;
                }
                Err(status) => {
                    let _ = respond(
                        &mut stream,
                        status,
                        "text/plain",
                        b"invalid request\n",
                        false,
                    );
                }
            }
        }
    })
}

pub fn field(id: i64, name: &str) -> Vec<u8> {
    SERVER.with_borrow(|server| {
        let Some((_, req)) = server.requests.get(&id) else {
            return Vec::new();
        };
        match name {
            "http_method" => req.method.clone(),
            "http_path" => req.path.clone(),
            "http_body" => req.body.clone(),
            _ => Vec::new(),
        }
    })
}

pub fn reply(id: i64, status: i64, mime: &[u8], body: &[u8]) -> i64 {
    let Some((mut stream, req)) = SERVER.with_borrow_mut(|s| s.requests.remove(&id)) else {
        return -1;
    };
    if !(200..=599).contains(&status)
        || mime.is_empty()
        || !mime.iter().all(|b| matches!(b, 32..=126))
    {
        return -1;
    }
    let mime = std::str::from_utf8(mime).unwrap(); // printable ASCII
    if respond(
        &mut stream,
        status as u16,
        mime,
        body,
        req.method == b"HEAD",
    )
    .is_ok()
    {
        0
    } else {
        -1
    }
}

pub fn quote(input: &[u8]) -> Vec<u8> {
    use std::fmt::Write;
    let mut out = String::from("\"");
    for ch in String::from_utf8_lossy(input).chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0'..='\x1f' => write!(out, "\\u{:04x}", ch as u32).unwrap(),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out.into_bytes()
}

pub fn read_text(path: &[u8]) -> Vec<u8> {
    std::str::from_utf8(path)
        .ok()
        .and_then(|s| fs::read(s).ok())
        .unwrap_or_default()
}

pub fn write_text(path: &[u8], data: &[u8]) -> i64 {
    let Ok(path) = std::str::from_utf8(path) else {
        return -1;
    };
    let path = Path::new(path);
    let Some(name) = path.file_name() else {
        return -1;
    };
    // Replacing in the same directory keeps a partial file out of subsequent reads.
    let tmp = path.with_file_name(format!(
        ".{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ));
    let Ok(mut file) = fs::File::create_new(&tmp) else {
        return -1;
    };
    let result = file.write_all(data).and_then(|_| file.sync_all());
    drop(file);
    if result.and_then(|_| fs::rename(&tmp, path)).is_err() {
        let _ = fs::remove_file(tmp);
        return -1;
    }
    0
}
