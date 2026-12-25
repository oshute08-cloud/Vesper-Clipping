//! A small RTMP and RTMPS publisher for FLV that FFmpeg has already encoded.
//! The queue is bounded. When the network is too slow, whole groups of
//! pictures are dropped, so the encoder never waits and the picture stays
//! intact. After a lost connection it goes on at the next key frame.
use super::{session::Gate, *};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io::Write,
    net::{TcpStream, ToSocketAddrs},
    sync::{Condvar, atomic::AtomicU64},
};

const CHUNK: usize = 4096;
const PATIENCE: Duration = Duration::from_secs(10);

pub struct Server {
    secure: bool,
    host: String,
    port: u16,
    app: String,
    url: String,
}
impl Server {
    /// `rtmp://host:port/app` or `rtmps://…`, and nothing unusual.
    pub fn parse(address: &str) -> Option<Self> {
        let address = address.trim().trim_end_matches('/');
        let (scheme, rest) = address.split_once("://")?;
        let secure = match scheme {
            "rtmp" => false,
            "rtmps" => true,
            _ => return None,
        };
        let (place, app) = rest.split_once('/').unwrap_or((rest, ""));
        let (host, port) = match place.split_once(':') {
            Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => {
                (host, port.parse().ok().filter(|p| *p != 0)?)
            }
            Some(_) => return None,
            None => (place, if secure { 443 } else { 1935 }),
        };
        let plain = |text: &str, more: &str| {
            text.chars()
                .all(|c| c.is_ascii_alphanumeric() || more.contains(c))
        };
        (!host.is_empty() && plain(host, ".-") && plain(app, "._-/")).then(|| Self {
            secure,
            host: host.into(),
            port,
            app: app.trim_matches('/').into(),
            url: format!("{scheme}://{place}/{}", app.trim_matches('/')),
        })
    }
}

/// Why a connection ended.
enum Lost {
    Network,
    /// The service answered and does not want this stream.
    Refused,
    Certificate,
}
impl From<io::Error> for Lost {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::PermissionDenied => Self::Certificate,
            _ => Self::Network,
        }
    }
}

// AMF0, only what publishing needs.
fn name(out: &mut Vec<u8>, text: &str) {
    out.extend((text.len() as u16).to_be_bytes());
    out.extend(text.as_bytes());
}
fn pack(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Bool(v) => out.extend([1, u8::from(*v)]),
        Value::Number(v) => {
            out.push(0);
            out.extend(v.as_f64().unwrap_or(0.).to_be_bytes());
        }
        Value::String(v) => {
            out.push(2);
            name(out, v);
        }
        Value::Object(map) => {
            out.push(3);
            for (key, value) in map {
                name(out, key);
                pack(out, value);
            }
            out.extend([0, 0, 9]);
        }
        _ => out.push(5),
    }
}
/// The next value of a command. Unknown types end the list.
fn unpack(data: &mut &[u8], depth: u32) -> Option<Value> {
    fn take<'a>(data: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
        let (now, rest) = data.split_at_checked(count)?;
        *data = rest;
        Some(now)
    }
    fn text(data: &mut &[u8]) -> Option<String> {
        let size = u16::from_be_bytes(take(data, 2)?.try_into().ok()?);
        Some(String::from_utf8_lossy(take(data, size.into())?).into())
    }
    let kind = take(data, 1)?[0];
    Some(match kind {
        0 => json!(f64::from_be_bytes(take(data, 8)?.try_into().ok()?)),
        1 => json!(take(data, 1)?[0] != 0),
        2 => text(data)?.into(),
        3 | 8 if depth < 8 => {
            if kind == 8 {
                take(data, 4)?;
            }
            let mut map = serde_json::Map::new();
            while !data.starts_with(&[0, 0, 9]) {
                if map.len() > 256 {
                    return None;
                }
                let key = text(data)?;
                map.insert(key, unpack(data, depth + 1)?);
            }
            take(data, 3)?;
            map.into()
        }
        5 | 6 => Value::Null,
        _ => return None,
    })
}

enum Wire {
    Plain(TcpStream),
    Secure(Box<tls::Tls>),
}
impl Wire {
    fn socket(&self) -> &TcpStream {
        match self {
            Self::Plain(socket) => socket,
            Self::Secure(link) => link.socket(),
        }
    }
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(socket) => socket.read(out),
            Self::Secure(link) => link.read(out),
        }
    }
    fn send(&mut self, data: &[u8]) -> io::Result<()> {
        match self {
            Self::Plain(socket) => socket.write_all(data),
            Self::Secure(link) => link.write_all(data),
        }
    }
    /// Whether an answer, or the end, has already arrived.
    fn ready(&mut self) -> io::Result<bool> {
        if let Self::Secure(link) = self
            && link.pending()?
        {
            return Ok(true);
        }
        let socket = self.socket();
        socket.set_nonblocking(true)?;
        let found = socket.peek(&mut [0]);
        socket.set_nonblocking(false)?;
        match found {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
            other => other.map(|_| true),
        }
    }
}

#[derive(Default)]
struct Channel {
    size: usize,
    kind: u8,
    long: bool,
    data: Vec<u8>,
}
struct Connection {
    wire: Wire,
    key: String,
    inward: VecDeque<u8>,
    channels: HashMap<u32, Channel>,
    size: usize,
    window: u64,
    received: u64,
    acknowledged: u64,
    commands: VecDeque<Vec<Value>>,
    stream: u32,
}
impl Connection {
    fn open(server: &Server, key: &str) -> Result<Self, Lost> {
        let mut last = io::Error::from(io::ErrorKind::NotFound);
        let mut found = None;
        for address in (server.host.as_str(), server.port).to_socket_addrs()? {
            match TcpStream::connect_timeout(&address, PATIENCE) {
                Ok(socket) => {
                    found = Some(socket);
                    break;
                }
                Err(error) => last = error,
            }
        }
        let Some(socket) = found else {
            // A firewall says "denied" too. That is not about a certificate.
            let _ = last;
            return Err(Lost::Network);
        };
        socket.set_nodelay(true)?;
        socket.set_read_timeout(Some(PATIENCE))?;
        socket.set_write_timeout(Some(PATIENCE))?;
        let wire = if server.secure {
            #[cfg(test)]
            let link = tls::tests::connect_unchecked(socket, &server.host)?;
            #[cfg(not(test))]
            let link = tls::Tls::connect(socket, &server.host)?;
            Wire::Secure(link.into())
        } else {
            Wire::Plain(socket)
        };
        let mut link = Self {
            wire,
            key: key.into(),
            inward: VecDeque::new(),
            channels: HashMap::new(),
            size: 128,
            window: 2_500_000,
            received: 0,
            acknowledged: 0,
            commands: VecDeque::new(),
            stream: 1,
        };
        link.begin(server)?;
        Ok(link)
    }

    // Reading
    fn take(&mut self, count: usize) -> Result<Vec<u8>, Lost> {
        let mut block = [0; 1 << 14];
        while self.inward.len() < count {
            let read = self.wire.read(&mut block)?;
            if read == 0 {
                return Err(Lost::Network);
            }
            self.received += read as u64;
            self.inward.extend(&block[..read]);
        }
        Ok(self.inward.drain(..count).collect())
    }
    /// Read one chunk. Returns a message when that completed it.
    fn message(&mut self) -> Result<Option<(u8, Vec<u8>)>, Lost> {
        let first = self.take(1)?[0];
        let kind = first >> 6;
        let id = match first & 63 {
            0 => 64 + u32::from(self.take(1)?[0]),
            1 => {
                let more = self.take(2)?;
                64 + u32::from(u16::from_le_bytes([more[0], more[1]]))
            }
            id => id.into(),
        };
        if self.channels.len() > 64 {
            return Err(Lost::Network);
        }
        let mut channel = self.channels.remove(&id).unwrap_or_default();
        if kind < 3 {
            let head = self.take([11, 7, 3][usize::from(kind)])?;
            channel.long = head[..3] == [255; 3];
            if kind < 2 {
                channel.size = big(&head[3..6]);
                channel.kind = head[6];
            }
        }
        if channel.long {
            self.take(4)?;
        }
        if channel.size > 1 << 20 {
            return Err(Lost::Network);
        }
        let left = channel.size.saturating_sub(channel.data.len());
        channel.data.extend(self.take(left.min(self.size))?);
        let done = channel.data.len() >= channel.size;
        let found = done.then(|| (channel.kind, std::mem::take(&mut channel.data)));
        self.channels.insert(id, channel);
        Ok(found)
    }
    fn handle(&mut self) -> Result<(), Lost> {
        let found = self.message()?;
        if self.received - self.acknowledged > self.window / 2 {
            self.acknowledged = self.received;
            self.send(2, 3, 0, &(self.received as u32).to_be_bytes(), 0)?;
        }
        let Some((kind, data)) = found else {
            return Ok(());
        };
        match kind {
            1 if data.len() >= 4 => {
                self.size = (big(&data[..4]) & 0x7fff_ffff).clamp(1, 1 << 20);
            }
            5 if data.len() >= 4 => self.window = big(&data[..4]).max(65536) as u64,
            4 if data.starts_with(&[0, 6]) && data.len() >= 6 => {
                // A ping.
                let answer = [&[0, 7], &data[2..6]].concat();
                self.send(2, 4, 0, &answer, 0)?;
            }
            17 | 20 => {
                let mut rest = &data[usize::from(kind == 17).min(data.len())..];
                let mut values = vec![];
                while values.len() < 64
                    && let Some(value) = unpack(&mut rest, 0)
                {
                    values.push(value);
                }
                let last = values.last().unwrap_or(&Value::Null);
                if values.first() == Some(&json!("onStatus")) && last["level"] == "error" {
                    return Err(Lost::Refused);
                }
                self.commands.push_back(values);
            }
            _ => {}
        }
        Ok(())
    }
    /// Answer everything that has already arrived, without waiting.
    fn listen(&mut self) -> Result<(), Lost> {
        while !self.inward.is_empty() || self.wire.ready()? {
            self.handle()?;
        }
        Ok(())
    }
    fn answer(&mut self, wanted: impl Fn(&[Value]) -> bool) -> Result<Vec<Value>, Lost> {
        let until = Instant::now() + PATIENCE;
        while Instant::now() < until {
            while let Some(values) = self.commands.pop_front() {
                // Two optional commands may fail.
                let optional = matches!(values.get(1).and_then(Value::as_f64), Some(2. | 3.));
                if values.first() == Some(&json!("_error")) && !optional {
                    return Err(Lost::Refused);
                }
                if wanted(&values) {
                    return Ok(values);
                }
            }
            self.handle()?;
        }
        Err(Lost::Network)
    }

    // Writing
    fn send(
        &mut self,
        channel: u8,
        kind: u8,
        stamp: u32,
        data: &[u8],
        stream: u32,
    ) -> Result<(), Lost> {
        let late = stamp >= 0xff_ffff;
        let extra = stamp.to_be_bytes();
        let extra = if late { &extra[..] } else { &[] };
        let mut out = Vec::with_capacity(data.len() + data.len() / CHUNK * 5 + 16);
        out.push(channel);
        out.extend(&(if late { 0xff_ffff } else { stamp }).to_be_bytes()[1..]);
        out.extend(&(data.len() as u32).to_be_bytes()[1..]);
        out.push(kind);
        out.extend(stream.to_le_bytes());
        out.extend(extra);
        for (i, part) in data.chunks(CHUNK).enumerate() {
            if i > 0 {
                out.push(0xc0 | channel);
                out.extend(extra);
            }
            out.extend(part);
        }
        Ok(self.wire.send(&out)?)
    }
    fn command(&mut self, values: &[Value], stream: u32) -> Result<(), Lost> {
        let mut data = vec![];
        for value in values {
            pack(&mut data, value);
        }
        self.send(if stream == 0 { 3 } else { 8 }, 20, 0, &data, stream)
    }
    fn begin(&mut self, server: &Server) -> Result<(), Lost> {
        let mut first = vec![3];
        first.extend([0; 8]);
        while first.len() < 1537 {
            first.extend(unique().as_bytes());
        }
        first.truncate(1537);
        self.wire.send(&first)?;
        let reply = self.take(1537)?;
        if reply[0] != 3 {
            return Err(Lost::Network);
        }
        self.wire.send(&reply[1..])?;
        self.take(1536)?;
        self.send(2, 1, 0, &(CHUNK as u32).to_be_bytes(), 0)?;
        let about = json!({"app": server.app, "type": "nonprivate",
            "flashVer": "FMLE/3.0 (compatible; Vesper)", "tcUrl": server.url});
        self.command(&["connect".into(), 1.into(), about], 0)?;
        self.answer(|v| v.starts_with(&[json!("_result"), json!(1.0)]))?;
        let key = Value::from(self.key.as_str());
        let null = Value::Null;
        self.command(
            &["releaseStream".into(), 2.into(), null.clone(), key.clone()],
            0,
        )?;
        self.command(
            &["FCPublish".into(), 3.into(), null.clone(), key.clone()],
            0,
        )?;
        self.command(&["createStream".into(), 4.into(), null.clone()], 0)?;
        let made = self.answer(|v| v.starts_with(&[json!("_result"), json!(4.0)]))?;
        self.stream = made.get(3).and_then(Value::as_f64).ok_or(Lost::Network)? as u32;
        let publish = ["publish".into(), 5.into(), null, key, "live".into()];
        self.command(&publish, self.stream)?;
        self.answer(|v| {
            v.first() == Some(&json!("onStatus"))
                && v.last()
                    .is_some_and(|i| i["code"] == "NetStream.Publish.Start")
        })?;
        Ok(())
    }
    fn close(mut self) {
        let key = Value::from(self.key.as_str());
        let stream = self.stream;
        let _ = self.command(&["FCUnpublish".into(), 6.into(), Value::Null, key], 0);
        let _ = self.command(
            &["deleteStream".into(), 7.into(), Value::Null, stream.into()],
            0,
        );
        let _ = self.wire.socket().shutdown(std::net::Shutdown::Write);
    }
}
fn big(data: &[u8]) -> usize {
    data.iter().fold(0, |all, v| all << 8 | usize::from(*v))
}

const SOUND: u8 = 8;
const VIDEO: u8 = 9;
const ABOUT: u8 = 18;
struct Tag {
    kind: u8,
    stamp: u32,
    data: Arc<[u8]>,
}
fn is_header(kind: u8, data: &[u8]) -> bool {
    data.len() > 1 && data[1] == 0 && (kind == VIDEO || (kind == SOUND && data[0] >> 4 == 10))
}
fn is_key(kind: u8, data: &[u8]) -> bool {
    kind == VIDEO && data.first().is_some_and(|v| v >> 4 == 1) && !is_header(kind, data)
}
fn next_tag(source: &mut impl Read) -> io::Result<Tag> {
    let mut head = [0; 11];
    source.read_exact(&mut head)?;
    let mut data = vec![0; big(&head[1..4])];
    source.read_exact(&mut data)?;
    source.read_exact(&mut [0; 4])?;
    Ok(Tag {
        kind: head[0],
        stamp: big(&head[4..7]) as u32 | u32::from(head[7]) << 24,
        data: data.into(),
    })
}

/// A few seconds of packets. Full means the network is too slow.
#[derive(Default)]
struct Waiting {
    items: VecDeque<Tag>,
    headers: HashMap<u8, Arc<[u8]>>,
    about: Option<Arc<[u8]>>,
    /// Pictures wait for a key frame, at the start and after a gap.
    flowing: bool,
    ended: bool,
}
#[derive(Default)]
struct Queue {
    held: Mutex<Waiting>,
    ready: Condvar,
    dropped: AtomicU64,
}
const LIMIT: u32 = 4000;
impl Queue {
    fn put(&self, tag: Tag) {
        let mut held = self.held.lock().unwrap();
        if tag.kind == ABOUT {
            held.about = Some(tag.data);
        } else if is_header(tag.kind, &tag.data) {
            held.headers.insert(tag.kind, tag.data);
        } else {
            if let Some(first) = held.items.front()
                && tag.stamp.saturating_sub(first.stamp) > LIMIT
            {
                self.clear(&mut held);
            }
            if !held.flowing {
                if !is_key(tag.kind, &tag.data) {
                    let lost = u64::from(tag.kind == VIDEO);
                    self.dropped.fetch_add(lost, Ordering::Relaxed);
                    return;
                }
                held.flowing = true;
            }
            held.items.push_back(tag);
            self.ready.notify_one();
        }
    }
    fn clear(&self, held: &mut Waiting) {
        let lost = held.items.iter().filter(|t| t.kind == VIDEO).count();
        self.dropped.fetch_add(lost as u64, Ordering::Relaxed);
        held.items.clear();
        held.flowing = false;
    }
    /// The next packet with its stream header. False once nothing will come.
    #[allow(clippy::type_complexity)]
    fn get(&self) -> (Option<(Tag, Option<Arc<[u8]>>, Option<Arc<[u8]>>)>, bool) {
        let held = self.held.lock().unwrap();
        let limit = Duration::from_millis(250);
        let idle = |held: &mut Waiting| held.items.is_empty() && !held.ended;
        let mut held = self.ready.wait_timeout_while(held, limit, idle).unwrap().0;
        let next = held.items.pop_front().map(|tag| {
            let header = held.headers.get(&tag.kind).cloned();
            (tag, header, held.about.clone())
        });
        let more = next.is_some() || !held.ended;
        (next, more)
    }
    fn end(&self) {
        self.held.lock().unwrap().ended = true;
        self.ready.notify_all();
    }
}

/// Sends a queue to one server until it ends. `event` gets live, lost,
/// refused and certificate.
pub struct Publisher {
    queue: Queue,
    pub sent: AtomicU64,
    stop: Gate,
    finished: Gate,
}
impl Publisher {
    pub fn start(server: Server, key: String, event: impl Fn(&str) + Send + 'static) -> Arc<Self> {
        let publisher = Arc::new(Self {
            queue: Queue::default(),
            sent: AtomicU64::new(0),
            stop: Gate::default(),
            finished: Gate::default(),
        });
        let worker = publisher.clone();
        thread::spawn(move || {
            worker.run(&server, &key, &event);
            worker.finished.open();
        });
        publisher
    }
    pub fn dropped(&self) -> u64 {
        self.queue.dropped.load(Ordering::Relaxed)
    }
    /// Queue everything FFmpeg writes.
    pub fn read(&self, source: impl Read) {
        let mut source = io::BufReader::with_capacity(1 << 16, source);
        let mut head = [0; 13];
        if source.read_exact(&mut head).is_ok() && head.starts_with(b"FLV") {
            while let Ok(tag) = next_tag(&mut source) {
                self.queue.put(tag);
            }
        }
        self.queue.end();
    }
    fn run(&self, server: &Server, key: &str, event: &dyn Fn(&str)) {
        let (mut failures, mut refusals, mut ever) = (0usize, 0, false);
        while !self.stop.is_open() && !self.queue.held.lock().unwrap().ended {
            let result = Connection::open(server, key).and_then(|mut link| {
                self.queue.clear(&mut self.queue.held.lock().unwrap());
                event("live");
                // A long stream may lose its connection many times.
                (ever, failures, refusals) = (true, 0, 0);
                self.pump(&mut link)?;
                link.close();
                Ok(())
            });
            match result {
                Ok(()) => return,
                Err(Lost::Certificate) => return event("certificate"),
                Err(Lost::Refused) => {
                    refusals += 1;
                    // Services refuse a return until the old link times out.
                    if !ever || refusals > 8 {
                        return event("refused");
                    }
                }
                Err(Lost::Network) => {}
            }
            event("lost");
            if self
                .stop
                .wait(Duration::from_secs([1, 2, 4, 8, 15][failures.min(4)]))
            {
                return;
            }
            failures += 1;
        }
    }
    fn pump(&self, link: &mut Connection) -> Result<(), Lost> {
        let mut origin = None;
        let mut spoken: HashMap<u8, Arc<[u8]>> = HashMap::new();
        while !self.stop.is_open() {
            let (item, more) = self.queue.get();
            link.listen()?;
            let Some((tag, header, about)) = item else {
                if more {
                    continue;
                }
                return Ok(());
            };
            let stream = link.stream;
            if origin.is_none()
                && let Some(about) = about
            {
                let mut data = vec![];
                pack(&mut data, &"@setDataFrame".into());
                data.extend(&about[..]);
                link.send(4, ABOUT, 0, &data, stream)?;
            }
            let at = tag.stamp.saturating_sub(*origin.get_or_insert(tag.stamp));
            let channel = if tag.kind == SOUND { 4 } else { 6 };
            // Again after a new encoder start, which can change them.
            if let Some(header) = header
                && spoken.get(&tag.kind) != Some(&header)
            {
                link.send(channel, tag.kind, at, &header, stream)?;
                spoken.insert(tag.kind, header);
            }
            link.send(channel, tag.kind, at, &tag.data, stream)?;
            self.sent
                .fetch_add(tag.data.len() as u64, Ordering::Relaxed);
        }
        Ok(())
    }
    /// The last pictures may leave, but a stalled network has to let go.
    pub fn close(&self) {
        self.queue.end();
        if !self.finished.wait(Duration::from_secs(3)) {
            self.stop.open();
            self.finished.wait(Duration::from_secs(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses_are_strict() {
        let good = Server::parse("rtmps://live.example.com:443/app/").unwrap();
        assert!(good.secure && good.port == 443 && good.app == "app");
        assert_eq!(good.url, "rtmps://live.example.com:443/app");
        assert_eq!(Server::parse("rtmp://127.0.0.1/live").unwrap().port, 1935);
        for bad in [
            "http://a/b",
            "rtmp://",
            "rtmp://a b/c",
            "rtmp://a:99999/b",
            "rtmp://a:x/b",
            "rtmp://user@host/app",
            "rtmp://a/b?c",
            "rtmp://a:/b",
        ] {
            assert!(Server::parse(bad).is_none(), "{bad}");
        }
    }
    #[test]
    fn commands_survive_a_round_trip() {
        let all = json!(["publish", 5.0, null, {"a": "b", "c": {"d": true}}]);
        let mut data = vec![];
        for value in all.as_array().unwrap() {
            pack(&mut data, value);
        }
        let mut rest = &data[..];
        let mut back = vec![];
        while let Some(value) = unpack(&mut rest, 0) {
            back.push(value);
        }
        assert_eq!(Value::from(back), all);
        for cut in 0..data.len() {
            let mut rest = &data[..cut];
            while unpack(&mut rest, 0).is_some() {}
        }
    }
    fn tag(kind: u8, stamp: u32, data: &[u8]) -> Tag {
        Tag {
            kind,
            stamp,
            data: data.into(),
        }
    }
    #[test]
    fn a_slow_network_drops_whole_groups() {
        let queue = Queue::default();
        queue.put(tag(VIDEO, 0, &[0x17, 0, 1]));
        queue.put(tag(VIDEO, 0, &[0x27, 1]));
        assert_eq!(queue.dropped.load(Ordering::Relaxed), 1);
        for i in 0..300 {
            let kind = if i % 50 == 0 { 0x17 } else { 0x27 };
            queue.put(tag(VIDEO, i * 20, &[kind, 1]));
        }
        // Full at 4 seconds. Flow goes on with a key frame.
        let (next, _) = queue.get();
        let (first, header, _) = next.unwrap();
        assert!(is_key(first.kind, &first.data) && header.is_some());
        assert!(first.stamp > 4000 || first.stamp == 0);
        queue.end();
        while let (Some((later, ..)), _) = queue.get() {
            assert!(later.stamp - first.stamp <= LIMIT);
        }
        assert!(!queue.get().1);
    }
}
