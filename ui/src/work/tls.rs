//! An encrypted connection through SChannel, the part of Windows that browsers
//! and Windows Update rely on. Windows checks the certificate and the name.
use super::*;
use std::{io::Write, net::TcpStream, ptr::null, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authentication::Identity::*, Credentials::SecHandle},
};

pub struct Tls {
    socket: TcpStream,
    credentials: SecHandle,
    context: Option<SecHandle>,
    host: Vec<u16>,
    sizes: SecPkgContext_StreamSizes,
    /// Received and not decrypted, and decrypted and not read.
    sealed: Vec<u8>,
    opened: Vec<u8>,
    read: usize,
    ended: bool,
    out: Vec<u8>,
}
// The handles are only used through `&mut self`.
unsafe impl Send for Tls {}

fn failed(status: i32) -> io::Error {
    let certificate = matches!(
        status,
        SEC_E_UNTRUSTED_ROOT
            | SEC_E_WRONG_PRINCIPAL
            | SEC_E_CERT_EXPIRED
            | SEC_E_CERT_UNKNOWN
            | CERT_E_CN_NO_MATCH
            | CERT_E_UNTRUSTEDROOT
            | CERT_E_EXPIRED
    );
    io::Error::new(
        if certificate {
            io::ErrorKind::PermissionDenied
        } else {
            io::ErrorKind::ConnectionAborted
        },
        format!("TLS {status:#x}"),
    )
}
fn buffer(kind: u32, data: *mut u8, size: usize) -> SecBuffer {
    SecBuffer {
        cbBuffer: size as u32,
        BufferType: kind,
        pvBuffer: data.cast(),
    }
}
fn list(buffers: &mut [SecBuffer]) -> SecBufferDesc {
    SecBufferDesc {
        ulVersion: SECBUFFER_VERSION,
        cBuffers: buffers.len() as u32,
        pBuffers: buffers.as_mut_ptr(),
    }
}

impl Tls {
    pub fn connect(socket: TcpStream, host: &str) -> io::Result<Self> {
        Self::start(socket, host, SCH_CRED_AUTO_CRED_VALIDATION)
    }
    fn start(socket: TcpStream, host: &str, checks: u32) -> io::Result<Self> {
        let mut settings: SCH_CREDENTIALS = unsafe { std::mem::zeroed() };
        settings.dwVersion = SCH_CREDENTIALS_VERSION;
        settings.dwFlags = SCH_USE_STRONG_CRYPTO | SCH_CRED_NO_DEFAULT_CREDS | checks;
        let mut credentials: SecHandle = unsafe { std::mem::zeroed() };
        let status = unsafe {
            AcquireCredentialsHandleW(
                null(),
                UNISP_NAME_W,
                SECPKG_CRED_OUTBOUND,
                null(),
                (&raw const settings).cast(),
                None,
                null(),
                &mut credentials,
                null_mut(),
            )
        };
        if status != SEC_E_OK {
            return Err(failed(status));
        }
        let mut link = Self {
            socket,
            credentials,
            context: None,
            host: host.encode_utf16().chain([0]).collect(),
            sizes: unsafe { std::mem::zeroed() },
            sealed: vec![],
            opened: vec![],
            read: 0,
            ended: false,
            out: vec![],
        };
        link.handshake()?;
        let status = unsafe {
            QueryContextAttributesW(
                link.context.as_ref().unwrap(),
                SECPKG_ATTR_STREAM_SIZES,
                (&raw mut link.sizes).cast(),
            )
        };
        if status != SEC_E_OK {
            return Err(failed(status));
        }
        Ok(link)
    }
    fn receive(&mut self) -> io::Result<()> {
        let mut block = [0; 1 << 14];
        let count = self.socket.read(&mut block)?;
        if count == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.sealed.extend_from_slice(&block[..count]);
        Ok(())
    }
    /// Agree on keys, or continue that after the server asked for it.
    fn handshake(&mut self) -> io::Result<()> {
        let flags = ISC_REQ_SEQUENCE_DETECT
            | ISC_REQ_REPLAY_DETECT
            | ISC_REQ_CONFIDENTIALITY
            | ISC_REQ_ALLOCATE_MEMORY
            | ISC_REQ_STREAM;
        let mut anonymous = false;
        loop {
            let mut input = [
                buffer(SECBUFFER_TOKEN, self.sealed.as_mut_ptr(), self.sealed.len()),
                buffer(SECBUFFER_EMPTY, null_mut(), 0),
            ];
            let input_list = list(&mut input);
            let mut output = [buffer(SECBUFFER_TOKEN, null_mut(), 0)];
            let mut output_list = list(&mut output);
            let mut made: SecHandle = unsafe { std::mem::zeroed() };
            let mut granted = 0;
            let first = self.context.is_none();
            let status = unsafe {
                InitializeSecurityContextW(
                    &self.credentials,
                    self.context.as_ref().map_or(null(), |c| c),
                    self.host.as_ptr(),
                    flags,
                    0,
                    0,
                    if first { null() } else { &input_list },
                    0,
                    if first { &mut made } else { null_mut() },
                    &mut output_list,
                    &mut granted,
                    null_mut(),
                )
            };
            let token = output[0];
            let mut answer = vec![];
            if !token.pvBuffer.is_null() {
                unsafe {
                    let data = token.pvBuffer.cast::<u8>();
                    answer.extend_from_slice(std::slice::from_raw_parts(
                        data,
                        token.cbBuffer as usize,
                    ));
                    FreeContextBuffer(token.pvBuffer);
                }
            }
            if first && (status == SEC_I_CONTINUE_NEEDED || status == SEC_E_OK) {
                self.context = Some(made);
            }
            match status {
                SEC_E_INCOMPLETE_MESSAGE => {
                    self.receive()?;
                    continue;
                }
                // The server would like a certificate from us. Go on without.
                SEC_I_INCOMPLETE_CREDENTIALS if !anonymous => {
                    anonymous = true;
                    continue;
                }
                SEC_E_OK | SEC_I_CONTINUE_NEEDED => {}
                _ => return Err(failed(status)),
            }
            self.socket.write_all(&answer)?;
            if !first {
                let extra = if input[1].BufferType == SECBUFFER_EXTRA {
                    input[1].cbBuffer as usize
                } else {
                    0
                };
                self.sealed.drain(..self.sealed.len() - extra);
            }
            if status == SEC_E_OK {
                return Ok(());
            }
            if self.sealed.is_empty() {
                self.receive()?;
            }
        }
    }
    /// Decrypt one record. False when it has not arrived whole.
    fn open(&mut self) -> io::Result<bool> {
        if self.sealed.is_empty() || self.ended {
            return Ok(false);
        }
        let mut parts = [
            buffer(SECBUFFER_DATA, self.sealed.as_mut_ptr(), self.sealed.len()),
            buffer(SECBUFFER_EMPTY, null_mut(), 0),
            buffer(SECBUFFER_EMPTY, null_mut(), 0),
            buffer(SECBUFFER_EMPTY, null_mut(), 0),
        ];
        let message = list(&mut parts);
        let context = self.context.as_ref().unwrap();
        let status = unsafe { DecryptMessage(context, &message, 0, null_mut()) };
        match status {
            SEC_E_INCOMPLETE_MESSAGE => return Ok(false),
            SEC_I_CONTEXT_EXPIRED => {
                self.ended = true;
                return Ok(true);
            }
            SEC_E_OK | SEC_I_RENEGOTIATE => {}
            _ => return Err(failed(status)),
        }
        let mut extra = 0;
        for part in parts {
            if part.BufferType == SECBUFFER_DATA && part.cbBuffer > 0 {
                // Decrypted in place, inside `sealed`.
                self.opened.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(part.pvBuffer.cast::<u8>(), part.cbBuffer as usize)
                });
            } else if part.BufferType == SECBUFFER_EXTRA {
                extra = part.cbBuffer as usize;
            }
        }
        self.sealed.drain(..self.sealed.len() - extra);
        if status == SEC_I_RENEGOTIATE {
            // New keys or a session ticket, not data.
            self.handshake()?;
        }
        Ok(true)
    }
    pub fn socket(&self) -> &TcpStream {
        &self.socket
    }
    /// Whether something can be read without waiting for the network.
    pub fn pending(&mut self) -> io::Result<bool> {
        while self.read == self.opened.len() && self.open()? {
            if self.ended {
                return Ok(true);
            }
        }
        Ok(self.read < self.opened.len())
    }
}
impl Read for Tls {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while !self.pending()? {
            self.receive()?;
        }
        let count = out.len().min(self.opened.len() - self.read);
        out[..count].copy_from_slice(&self.opened[self.read..][..count]);
        self.read += count;
        if self.read == self.opened.len() {
            self.opened.clear();
            self.read = 0;
        }
        Ok(count)
    }
}
impl Write for Tls {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let count = data.len().min(self.sizes.cbMaximumMessage as usize);
        let head = self.sizes.cbHeader as usize;
        self.out.clear();
        self.out.resize(head, 0);
        self.out.extend_from_slice(&data[..count]);
        self.out
            .resize(head + count + self.sizes.cbTrailer as usize, 0);
        let start = self.out.as_mut_ptr();
        let mut parts = unsafe {
            [
                buffer(SECBUFFER_STREAM_HEADER, start, head),
                buffer(SECBUFFER_DATA, start.add(head), count),
                buffer(
                    SECBUFFER_STREAM_TRAILER,
                    start.add(head + count),
                    self.sizes.cbTrailer as usize,
                ),
                buffer(SECBUFFER_EMPTY, null_mut(), 0),
            ]
        };
        let message = list(&mut parts);
        let status = unsafe { EncryptMessage(self.context.as_ref().unwrap(), 0, &message, 0) };
        if status != SEC_E_OK {
            return Err(failed(status));
        }
        let size: u32 = parts[..3].iter().map(|p| p.cbBuffer).sum();
        self.socket.write_all(&self.out[..size as usize])?;
        Ok(count)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}
impl Drop for Tls {
    fn drop(&mut self) {
        unsafe {
            if let Some(context) = &self.context {
                DeleteSecurityContext(context);
            }
            FreeCredentialsHandle(&self.credentials);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    /// For a receiver on this computer, which has no trusted certificate.
    pub fn connect_unchecked(socket: TcpStream, host: &str) -> io::Result<Tls> {
        Tls::start(socket, host, SCH_CRED_MANUAL_CRED_VALIDATION)
    }
    fn dial(host: &str) -> TcpStream {
        let socket = TcpStream::connect((host, 443)).unwrap();
        let limit = Some(Duration::from_secs(10));
        socket.set_read_timeout(limit).unwrap();
        socket
    }
    /// Needs the internet. Asks a public page for its headers.
    #[test]
    #[ignore]
    fn public_servers_are_checked() {
        for host in ["www.microsoft.com", "www.example.com"] {
            let mut link = Tls::connect(dial(host), host).unwrap();
            write!(
                link,
                "HEAD / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut answer = vec![];
            let _ = link.read_to_end(&mut answer);
            assert!(answer.starts_with(b"HTTP/1.1 "), "{host}");
        }
        let wrong = Tls::connect(dial("www.microsoft.com"), "www.example.com");
        assert_eq!(wrong.err().unwrap().kind(), io::ErrorKind::PermissionDenied);
    }
    /// `VESPER_TEST_TLS` is the port of a local server that sends back what it
    /// gets, with a certificate that nobody trusts.
    #[test]
    #[ignore]
    fn a_local_server_echoes_a_lot() {
        let port: u16 = std::env::var("VESPER_TEST_TLS").unwrap().parse().unwrap();
        let dial = || TcpStream::connect(("127.0.0.1", port)).unwrap();
        let refused = Tls::connect(dial(), "localhost").err().unwrap();
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied, "{refused}");
        let mut link = connect_unchecked(dial(), "localhost").unwrap();
        for size in [1, 100, 16384, 16385, 3_000_000] {
            let data: Vec<u8> = (0..size).map(|i| (i * 7 / 3) as u8).collect();
            let mut back = vec![0; size];
            for (from, to) in data.chunks(1 << 16).zip(back.chunks_mut(1 << 16)) {
                link.write_all(from).unwrap();
                link.read_exact(to).unwrap();
            }
            assert!(data == back, "{size}");
        }
    }
}
