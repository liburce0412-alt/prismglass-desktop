use std::{
    ffi::c_void,
    io,
    mem::size_of,
    net::Ipv4Addr,
    ptr::{null, null_mut},
    time::Instant,
};

use url::{Position, Url};
use windows_sys::Win32::Networking::WinHttp::*;

use crate::Error;

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, Error> {
        if raw.is_null() {
            Err(last_error())
        } else {
            Ok(Self(raw))
        }
    }

    fn option(&self, name: u32, value: u32) -> Result<(), Error> {
        // SAFETY: the handle owns a WinHTTP object and value lives through the call.
        checked(unsafe {
            WinHttpSetOption(
                self.0,
                name,
                (&value as *const u32).cast(),
                size_of::<u32>() as u32,
            )
        })
    }

    fn remaining(&self, deadline: Instant) -> Result<(), Error> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(Error::Timeout);
        }
        let ms = remaining.as_millis().max(1) as i32;
        // SAFETY: all calls on this request are synchronous and this handle remains owned.
        checked(unsafe { WinHttpSetTimeouts(self.0, ms, ms, ms, ms) })
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle returned by the synchronous WinHTTP API is uniquely owned.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn last_error() -> Error {
    match io::Error::last_os_error()
        .raw_os_error()
        .map(|code| code as u32)
    {
        Some(ERROR_WINHTTP_TIMEOUT) => Error::Timeout,
        Some(ERROR_WINHTTP_NAME_NOT_RESOLVED) => Error::NameResolution,
        Some(ERROR_WINHTTP_CANNOT_CONNECT | ERROR_WINHTTP_CONNECTION_ERROR) => Error::Connection,
        Some(ERROR_WINHTTP_SECURE_FAILURE | ERROR_WINHTTP_SECURE_CHANNEL_ERROR) => {
            Error::SecureConnection
        }
        _ => Error::Transfer,
    }
}

fn checked(result: i32) -> Result<(), Error> {
    if result == 0 {
        Err(last_error())
    } else {
        Ok(())
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub(super) fn download(
    url: &Url,
    address: Option<Ipv4Addr>,
    deadline: Instant,
    limit: usize,
) -> Result<String, Error> {
    let agent = wide(concat!("PrismGlass Weather/", env!("CARGO_PKG_VERSION")));
    let host = wide(url.host_str().ok_or(Error::BadResponse)?);
    let path = wide(&url[Position::BeforePath..]);
    let get = wide("GET");
    let accept = wide(match url.path() {
        "/resolve" | "/dns-query" => "Accept: application/dns-json\r\n",
        _ if url.host_str() == Some("www.msn.cn") => {
            "Accept: text/html\r\nAccept-Language: zh-CN\r\n"
        }
        _ => "Accept: application/json\r\n",
    });
    // SAFETY: WinHTTP receives terminated UTF-16 strings and bounded live output buffers.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            null(),
            null(),
            0,
        ))?;
        session.option(
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
        )?;
        session.option(WINHTTP_OPTION_CONNECT_RETRIES, 1)?;
        let connection = Handle::new(WinHttpConnect(session.0, host.as_ptr(), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            get.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE | WINHTTP_FLAG_ESCAPE_DISABLE,
        ))?;
        request.option(
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS,
        )?;
        if let Some(address) = address {
            let address = wide(&address.to_string());
            checked(WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_RESOLUTION_HOSTNAME,
                address.as_ptr().cast(),
                (address.len() * size_of::<u16>()) as u32,
            ))?;
        }
        // shortcut: WinHTTP applies per-operation deadlines; add cancellation if a hard wall-clock bound is required.
        request.remaining(deadline)?;
        checked(WinHttpSendRequest(
            request.0,
            accept.as_ptr(),
            u32::MAX,
            null(),
            0,
            0,
            0,
        ))?;
        request.remaining(deadline)?;
        checked(WinHttpReceiveResponse(request.0, null_mut()))?;

        let mut status = 0u32;
        let mut length = size_of::<u32>() as u32;
        checked(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut length,
            null_mut(),
        ))?;
        if !(200..300).contains(&status) {
            return Err(Error::Http(status as u16));
        }
        let mut body = Vec::new();
        let mut buffer = [0u8; 8192];
        loop {
            request.remaining(deadline)?;
            let read_limit = (limit + 1 - body.len()).min(buffer.len());
            let mut read = 0u32;
            checked(WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                read_limit as u32,
                &mut read,
            ))?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buffer[..read as usize]);
            if body.len() > limit {
                return Err(Error::BadResponse);
            }
        }
        String::from_utf8(body).map_err(|_| Error::BadResponse)
    }
}
