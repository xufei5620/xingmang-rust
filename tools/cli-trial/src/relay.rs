//! A localhost-only protocol fixture for fixed, synthetic inputs. No forwarding.
//! Keep counts and verdicts, never headers, payloads, CLI output or paths.
use crate::{
    Case, Result,
    shapes::{self, Response},
};
use serde_json::Value;
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tungstenite::{Message, accept_with_config, protocol::WebSocketConfig};
use xingmang_install_core::Tool;

const HEAD: usize = 64 * 1024;
const LIMIT: usize = 4 * 1024 * 1024;
const BAD: &str = "无法核实本机请求格式";
const KEY: &str = "测试请求未携带预定的合成密钥";
const MODEL: &str = "请求型号与选择的型号不一致";
const PROTOCOL: &str = "未使用该工具约定的中转协议";
const FAILURE: &str = "本机模拟中转未能完成请求";
const TOO_LARGE: &str = "请求超出测试上限";

#[derive(Default)]
pub(super) struct Counts {
    pub http: usize,
    pub websocket: usize,
    pub background: usize,
    pub disconnected: usize,
    wrong: Option<&'static str>,
}
impl Counts {
    fn complete(self) -> Result<Self> {
        if let Some(err) = self.wrong {
            return Err(err);
        }
        if self.disconnected != 0 && self.http <= self.disconnected {
            return Err("对话响应全部被中断，未确认送达");
        }
        if self.http + self.websocket == 0 {
            return Err("未收到来自工具的有效对话请求");
        }
        Ok(self)
    }
}
struct State {
    expected: Case,
    authority: String,
    stop: AtomicBool,
    results: Mutex<Counts>,
}
impl State {
    fn check(&self, model: Option<&str>, ws: bool, background: bool) -> Result<()> {
        let mut results = self.results.lock().map_err(|_| FAILURE)?;
        if background && self.expected.tool == Tool::Codex {
            results.background += 1;
        } else if model != Some(self.expected.model) {
            return Err(MODEL);
        } else if ws {
            results.websocket += 1;
        } else {
            results.http += 1;
        }
        Ok(())
    }
    // Grok can send several Responses requests for one prompt and close an
    // outstanding stream as it exits. All requests still have to pass the
    // protocol, key and model checks. A closed stream cannot by itself pass
    // the trial: require another complete HTTP reply, a successful process
    // exit and the exact synthetic answer on stdout.
    fn sent_http(&self, outcome: io::Result<()>) -> Result<()> {
        match outcome {
            Ok(()) => Ok(()),
            Err(e)
                if self.expected.tool == Tool::Grok
                    && matches!(
                        e.kind(),
                        io::ErrorKind::BrokenPipe
                            | io::ErrorKind::ConnectionReset
                            | io::ErrorKind::ConnectionAborted
                    ) =>
            {
                let mut counts = self.results.lock().map_err(|_| FAILURE)?;
                counts.disconnected += 1;
                Ok(())
            }
            Err(_) => Err("无法写入本机模拟对话响应"),
        }
    }
    fn reject(&self, err: &'static str) {
        if let Ok(mut results) = self.results.lock() {
            results.wrong.get_or_insert(err);
        }
    }
}

pub(super) struct Relay {
    state: Arc<State>,
    server: Option<JoinHandle<()>>,
}
impl Relay {
    pub fn start(expected: Case) -> Result<Self> {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| FAILURE)?;
        server.set_nonblocking(true).map_err(|_| FAILURE)?;
        let authority = server.local_addr().map_err(|_| FAILURE)?.to_string();
        let state = Arc::new(State {
            expected,
            authority,
            stop: false.into(),
            results: Mutex::default(),
        });
        let instance = state.clone();
        let server = thread::Builder::new()
            .spawn(move || listen(server, instance))
            .map_err(|_| FAILURE)?;
        Ok(Self {
            state,
            server: Some(server),
        })
    }
    pub fn origin(&self) -> String {
        format!("http://{}", self.state.authority)
    }
    fn stop(&mut self) -> Result<()> {
        self.state.stop.store(true, Ordering::Release);
        if let Some(handle) = self.server.take() {
            handle.join().map_err(|_| FAILURE)?;
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<Counts> {
        self.stop()?;
        let mut result = self.state.results.lock().map_err(|_| FAILURE)?;
        std::mem::take(&mut *result).complete()
    }
}
impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn listen(server: TcpListener, state: Arc<State>) {
    let mut workers = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(95);
    while !state.stop.load(Ordering::Acquire) && Instant::now() < deadline {
        match server.accept() {
            Ok((socket, peer)) if peer.ip().is_loopback() && workers.len() < 48 => {
                let owner = state.clone();
                let task = thread::Builder::new().spawn(move || {
                    if let Err(problem) = serve(socket, &owner) {
                        owner.reject(problem);
                    }
                });
                match task {
                    Ok(handle) => workers.push(handle),
                    Err(_) => {
                        state.reject(FAILURE);
                        break;
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(6))
            }
            _ => {
                state.reject(FAILURE);
                break;
            }
        }
    }
    drop(server);
    for worker in workers {
        if worker.join().is_err() {
            state.reject(FAILURE)
        }
    }
}

fn header<'a>(headers: &[httparse::Header<'a>], key: &str) -> Result<Option<&'a str>> {
    let mut fields = headers.iter().filter(|h| h.name.eq_ignore_ascii_case(key));
    let first = fields.next();
    if fields.next().is_some() {
        return Err(BAD);
    }
    first
        .map(|h| std::str::from_utf8(h.value).map_err(|_| BAD))
        .transpose()
}

fn matches_key(
    expected: &str,
    headers: &[httparse::Header<'_>],
    query: Option<&str>,
) -> Result<()> {
    let mut found = false;
    for name in ["authorization", "x-api-key", "x-goog-api-key"] {
        if let Some(value) = header(headers, name)? {
            if value.strip_prefix("Bearer ").unwrap_or(value) != expected {
                return Err(KEY);
            }
            found = true;
        }
    }
    if let Some(query) = query {
        for value in query.split('&').filter_map(|s| s.strip_prefix("key=")) {
            if value != expected {
                return Err(KEY);
            }
            found = true;
        }
    }
    found.then_some(()).ok_or(KEY)
}

fn serve(mut socket: TcpStream, state: &State) -> Result<()> {
    // Windows may inherit nonblocking mode from the listener. Workers
    // perform bounded blocking reads, including the first WS message.
    socket.set_nonblocking(false).map_err(|_| FAILURE)?;
    let timeout = Some(Duration::from_secs(4));
    socket.set_read_timeout(timeout).map_err(|_| FAILURE)?;
    socket.set_write_timeout(timeout).map_err(|_| FAILURE)?;
    let mut buf = Vec::new();
    let start = Instant::now();
    let mut block = [0u8; 8192];
    let limit = loop {
        if start.elapsed() > Duration::from_secs(8) {
            return Err(BAD);
        }
        let n = match socket.read(&mut block) {
            Ok(0) | Err(_) if buf.is_empty() => return Ok(()),
            Ok(0) | Err(_) => return Err(BAD),
            Ok(n) => n,
        };
        let offset = buf.len().saturating_sub(3);
        buf.extend_from_slice(&block[..n]);
        if let Some(last) = buf[offset..].windows(4).position(|s| s == b"\r\n\r\n") {
            break offset + last + 4;
        }
        if buf.len() >= HEAD {
            return Err(TOO_LARGE);
        }
    };
    if limit > HEAD {
        return Err(TOO_LARGE);
    }
    let mut headers = [httparse::EMPTY_HEADER; 128];
    let mut req = httparse::Request::new(&mut headers);
    if req.parse(&buf[..limit]).map_err(|_| BAD)? != httparse::Status::Complete(limit) {
        return Err(BAD);
    }
    if header(req.headers, "host")? != Some(state.authority.as_str())
        || header(req.headers, "origin")?.is_some()
    {
        return Err(BAD);
    }
    let url = req.path.ok_or(BAD)?;
    let (path, query) = url
        .split_once('?')
        .map_or((url, None), |(p, q)| (p, Some(q)));
    let method = req.method.ok_or(BAD)?;
    let bg = header(req.headers, "x-openai-memgen-request")?.is_some();
    if header(req.headers, "upgrade")?.is_some_and(|s| s.eq_ignore_ascii_case("websocket")) {
        if method != "GET"
            || path != "/v1/responses"
            || !matches!(state.expected.tool, Tool::Codex | Tool::Grok)
        {
            return Err(PROTOCOL);
        }
        matches_key(&state.expected.key, req.headers, None)?;
        return websocket(
            Buffered {
                prefix: io::Cursor::new(buf),
                socket,
            },
            state,
            bg,
        );
    }
    if method == "HEAD" || method == "GET" && matches!(path, "/" | "/api/hello") {
        return reply(&mut socket, 200, "text/plain", "");
    }
    let is_chat = method == "POST"
        && (matches!(
            path,
            "/v1/messages" | "/v1/responses" | "/v1/chat/completions"
        ) || path.starts_with("/v1beta/models/"));
    if !is_chat
        && !matches!(
            (method, path),
            ("GET", "/v1/models") | ("POST", "/v1/messages/count_tokens")
        )
    {
        return reply(&mut socket, 404, "application/json", "{}");
    }
    if header(req.headers, "transfer-encoding")?.is_some()
        || header(req.headers, "content-encoding")?.is_some_and(|s| s != "identity")
    {
        return Err("请求压缩或分块格式尚未处理");
    }
    let len = header(req.headers, "content-length")?
        .unwrap_or("0")
        .parse::<usize>()
        .map_err(|_| BAD)?;
    if len > LIMIT || buf.len() - limit > len {
        return Err(TOO_LARGE);
    }
    let mut bytes = vec![0; len];
    let end = buf.len() - limit;
    bytes[..end].copy_from_slice(&buf[limit..]);
    socket.read_exact(&mut bytes[end..]).map_err(|_| BAD)?;
    let data: Value = if len == 0 {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).map_err(|_| BAD)?
    };
    if is_chat {
        if matches_key(&state.expected.key, req.headers, query).is_err() {
            let _ = reply(&mut socket, 401, "application/json", "{}");
            return Err(KEY);
        }
        let model = match (state.expected.tool, path) {
            (Tool::Claude, "/v1/messages") | (Tool::Grok | Tool::Codex, "/v1/responses") => {
                data["model"].as_str()
            }
            (Tool::AntigravityCli, p) => p.strip_prefix("/v1beta/models/").and_then(|s| {
                s.strip_suffix(":streamGenerateContent")
                    .or_else(|| s.strip_suffix(":generateContent"))
            }),
            _ => return Err(PROTOCOL),
        };
        state.check(model, false, bg)?;
    }
    let shape =
        shapes::answer(path, state.expected.model, data["stream"] == true).ok_or(PROTOCOL)?;
    let (kind, text) = encode(shape);
    if is_chat {
        state.sent_http(write_reply(&mut socket, 200, kind, &text))
    } else {
        reply(&mut socket, 200, kind, &text)
    }
}

fn encode(shape: Response) -> (&'static str, String) {
    let (events, named, done) = match shape {
        Response::Json(value) => return ("application/json", value.to_string()),
        Response::Sse(events) => (events, false, false),
        Response::Events(events) => (events, true, false),
        Response::Done(events) => (events, false, true),
    };
    let mut body = String::new();
    for event in events {
        if named && let Some(kind) = event["type"].as_str() {
            body.push_str("event: ");
            body.push_str(kind);
            body.push('\n');
        }
        body.push_str("data: ");
        body.push_str(&event.to_string());
        body.push_str("\n\n");
    }
    if done {
        body.push_str("data: [DONE]\n\n")
    }
    ("text/event-stream", body)
}

fn reply(socket: &mut TcpStream, status: u16, kind: &str, body: &str) -> Result<()> {
    write_reply(socket, status, kind, body).map_err(|_| FAILURE)
}

fn write_reply(socket: &mut TcpStream, status: u16, kind: &str, body: &str) -> io::Result<()> {
    let reason = match status {
        200 => "OK",
        401 => "Unauthorized",
        _ => "Not Found",
    };
    let frame = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(frame.as_bytes())
}

// Let tungstenite do the entire handshake and framing on the same stream.
struct Buffered {
    prefix: io::Cursor<Vec<u8>>,
    socket: TcpStream,
}
impl Read for Buffered {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.prefix.read(out)?;
        if n == 0 { self.socket.read(out) } else { Ok(n) }
    }
}
impl Write for Buffered {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.socket.write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

fn websocket(stream: Buffered, state: &State, bg: bool) -> Result<()> {
    let config = WebSocketConfig::default()
        .max_message_size(Some(LIMIT))
        .max_frame_size(Some(LIMIT));
    let mut socket = accept_with_config(stream, Some(config)).map_err(|_| BAD)?;
    for _ in 0..32 {
        if state.stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let msg = match socket.read() {
            Ok(msg) => msg,
            Err(
                tungstenite::Error::Io(_)
                | tungstenite::Error::ConnectionClosed
                | tungstenite::Error::Protocol(
                    tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
                ),
            ) => return Ok(()),
            Err(_) => return Err(BAD),
        };
        match msg {
            Message::Text(data) => {
                let input: Value = serde_json::from_str(data.as_str()).map_err(|_| BAD)?;
                match input["type"].as_str() {
                    Some("response.cancel") => continue,
                    Some("response.create") => (),
                    _ => return Err(PROTOCOL),
                }
                state.check(input["model"].as_str(), true, bg)?;
                for ev in shapes::responses(state.expected.model) {
                    socket
                        .send(Message::Text(ev.to_string().into()))
                        .map_err(|_| FAILURE)?;
                }
            }
            Message::Close(_) => return Ok(()),
            Message::Ping(_) | Message::Pong(_) => {
                socket.flush().map_err(|_| FAILURE)?;
            }
            _ => return Err(PROTOCOL),
        }
    }
    Err(TOO_LARGE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use xingmang_account_core::Realm;
    #[test]
    fn errors_and_background_requests_never_count_as_success() {
        let state = State {
            expected: Case::new(Tool::Codex, Realm::Xingmang).unwrap(),
            authority: "127.0.0.1:1".into(),
            stop: false.into(),
            results: Mutex::default(),
        };
        assert!(state.check(Some("summary"), true, true).is_ok());
        assert_eq!(state.check(Some("wrong-model"), false, false), Err(MODEL));
        assert!(
            std::mem::take(&mut *state.results.lock().unwrap())
                .complete()
                .is_err()
        );
        assert!(state.check(Some(state.expected.model), true, false).is_ok());
        state.reject(KEY);
        assert!(
            std::mem::take(&mut *state.results.lock().unwrap())
                .complete()
                .is_err()
        );
    }
    fn fixture(tool: Tool) -> State {
        State {
            expected: Case::new(tool, Realm::Legacy).unwrap(),
            authority: "127.0.0.1:1".into(),
            stop: false.into(),
            results: Mutex::default(),
        }
    }

    #[test]
    fn grok_requires_a_complete_reply_even_if_the_process_closed_another_stream() {
        for kind in [
            io::ErrorKind::BrokenPipe,
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::ConnectionAborted,
        ] {
            for complete_reply in [false, true] {
                let state = fixture(Tool::Grok);
                state
                    .check(Some(state.expected.model), false, false)
                    .unwrap();
                state.sent_http(Err(kind.into())).unwrap();
                if complete_reply {
                    state
                        .check(Some(state.expected.model), false, false)
                        .unwrap();
                    state.sent_http(Ok(())).unwrap();
                }
                let counts = state.results.into_inner().unwrap();
                assert_eq!(counts.disconnected, 1);
                assert_eq!(counts.complete().is_ok(), complete_reply);
            }
        }
    }

    #[test]
    fn cancelled_response_does_not_mask_an_invalid_request_or_other_transport_error() {
        for reason in [KEY, MODEL, PROTOCOL, BAD] {
            let state = fixture(Tool::Grok);
            for _ in 0..2 {
                state
                    .check(Some(state.expected.model), false, false)
                    .unwrap();
            }
            state.sent_http(Ok(())).unwrap();
            state
                .sent_http(Err(io::ErrorKind::BrokenPipe.into()))
                .unwrap();
            state.reject(reason);
            assert_eq!(
                state.results.into_inner().unwrap().complete().err(),
                Some(reason)
            );
        }
        assert!(
            fixture(Tool::Grok)
                .sent_http(Err(io::ErrorKind::TimedOut.into()))
                .is_err()
        );
        for tool in [Tool::Codex, Tool::Claude, Tool::AntigravityCli] {
            assert!(
                fixture(tool)
                    .sent_http(Err(io::ErrorKind::BrokenPipe.into()))
                    .is_err()
            );
        }
    }

    #[test]
    fn missing_or_conflicting_credentials_are_not_accepted() {
        let one = httparse::Header {
            name: "Authorization",
            value: b"Bearer example",
        };
        let two = httparse::Header {
            name: "x-api-key",
            value: b"other",
        };
        assert_eq!(matches_key("example", &[], None), Err(KEY));
        assert!(matches_key("example", &[one], None).is_ok());
        assert!(matches_key("example", &[one, two], None).is_err());
        assert!(matches_key("example", &[one, one], None).is_err());
        assert!(matches_key("example", &[one], Some("key=other")).is_err());
    }
    #[test]
    fn synthetic_socket_accepts_responses_and_accounts_for_it_separately() {
        use tungstenite::client::IntoClientRequest;
        let case = Case::new(Tool::Codex, Realm::Xingmang).unwrap();
        let fixture = Relay::start(case.clone()).unwrap();
        let addr = &fixture.state.authority;
        let mut req = format!("ws://{addr}/v1/responses")
            .into_client_request()
            .unwrap();
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {}", case.key).parse().unwrap(),
        );
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (mut socket, _) = tungstenite::client(req, stream).unwrap();
        let body = serde_json::json!({"type":"response.create","model":case.model});
        socket.send(Message::Text(body.to_string().into())).unwrap();
        let mut done = false;
        for _ in 0..16 {
            let message = match socket.read() {
                Ok(msg) => msg,
                Err(err) => {
                    let stats = fixture.state.results.lock().unwrap();
                    panic!(
                        "synthetic client {err:?} verdict={:?}, ws={}",
                        stats.wrong, stats.websocket
                    );
                }
            };
            let data: Value = serde_json::from_slice(&message.into_data()).unwrap();
            if data["type"] == "response.completed" {
                done = true;
                break;
            }
        }
        assert!(done);
        socket.close(None).unwrap();
        drop(socket);
        let receipt = fixture.finish().unwrap();
        assert_eq!((receipt.http, receipt.websocket), (0, 1));
    }
}
