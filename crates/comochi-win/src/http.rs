//! Talking to a model server, over the system's own HTTP client. Plain HTTP is
//! only for this PC; anywhere else has to be HTTPS.

use crate::update::Handle;
use std::ffi::c_void;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

/// Larger answers are refused.
const MOST: usize = 8 << 20;
const CONNECT_MS: i32 = 3_000;
/// A small model on a slow processor can think for minutes.
const ANSWER_MS: i32 = 300_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl Address {
    pub fn parse(url: &str) -> Result<Address, String> {
        let bad = || format!("not a web address: {url}");
        let (secure, rest) = if let Some(rest) = url.strip_prefix("https://") {
            (true, rest)
        } else if let Some(rest) = url.strip_prefix("http://") {
            (false, rest)
        } else {
            return Err(bad());
        };
        let (place, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
        let default = if secure { 443 } else { 80 };
        let (host, port) = if let Some(v6) = place.strip_prefix('[') {
            let (host, port) = v6.split_once(']').ok_or_else(bad)?;
            (host, port.strip_prefix(':'))
        } else {
            match place.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (place, None),
            }
        };
        let port = match port {
            Some(p) => p.parse().map_err(|_| bad())?,
            None => default,
        };
        if host.is_empty() || host.contains(['@', ' ']) {
            return Err(bad());
        }
        let address = Address {
            secure,
            host: host.to_string(),
            port,
            path: path.trim_end_matches('/').to_string(),
        };
        if !secure && !address.is_here() {
            return Err(format!(
                "{} is not this PC, so its address has to be https",
                address.host
            ));
        }
        Ok(address)
    }

    /// On this PC, so nothing sent there leaves it.
    pub fn is_here(&self) -> bool {
        self.host.eq_ignore_ascii_case("localhost")
            || self
                .host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    }
}

/// Sends `body` as JSON (or asks, without one) and returns the status and
/// answer. `key` goes in the Authorization header.
pub fn json(
    to: &Address,
    path: &str,
    body: Option<&str>,
    key: Option<&str>,
) -> Result<(u32, Vec<u8>), String> {
    let failed = |what: &str, e: windows::core::Error| format!("{what}: {}", e.message());
    let mut headers = String::from("Content-Type: application/json\r\n");
    if let Some(key) = key {
        if key.contains(['\r', '\n']) {
            return Err("the key has a line break in it".into());
        }
        headers.push_str(&format!("Authorization: Bearer {key}\r\n"));
    }
    let headers: Vec<u16> = headers.encode_utf16().collect();
    let bytes = body.unwrap_or_default().as_bytes();
    unsafe {
        let session = Handle::new(
            WinHttpOpen(
                w!("CoMochi"),
                // This PC is never behind a proxy.
                if to.is_here() {
                    WINHTTP_ACCESS_TYPE_NO_PROXY
                } else {
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
                },
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ),
            "cannot start WinHTTP",
        )?;
        WinHttpSetTimeouts(session.0, CONNECT_MS, CONNECT_MS, ANSWER_MS, ANSWER_MS)
            .map_err(|e| failed("cannot set timeouts", e))?;
        let connection = Handle::new(
            WinHttpConnect(session.0, &HSTRING::from(to.host.as_str()), to.port, 0),
            &format!("cannot reach {}", to.host),
        )?;
        let request = Handle::new(
            WinHttpOpenRequest(
                connection.0,
                if body.is_some() {
                    w!("POST")
                } else {
                    w!("GET")
                },
                &HSTRING::from(format!("{}{path}", to.path)),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                if to.secure {
                    WINHTTP_FLAG_SECURE
                } else {
                    WINHTTP_OPEN_REQUEST_FLAGS(0)
                },
            ),
            "cannot make the request",
        )?;
        // A redirect could take the screen's text, and the key, elsewhere.
        let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
        WinHttpSetOption(
            Some(request.0.cast_const()),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&never),
        )
        .map_err(|e| failed("cannot refuse redirects", e))?;
        WinHttpSendRequest(
            request.0,
            Some(&headers),
            (!bytes.is_empty()).then_some(bytes.as_ptr().cast::<c_void>()),
            bytes.len() as u32,
            bytes.len() as u32,
            0,
        )
        .map_err(|e| failed(&format!("cannot reach {}:{}", to.host, to.port), e))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| failed(&format!("no answer from {}", to.host), e))?;
        let mut status = 0u32;
        let mut length = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(std::ptr::from_mut(&mut status).cast()),
            &mut length,
            std::ptr::null_mut(),
        )
        .map_err(|e| failed("no status", e))?;
        let mut answer = Vec::new();
        let mut buffer = vec![0u8; 64 << 10];
        loop {
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut read,
            )
            .map_err(|e| failed("the answer broke off", e))?;
            if read == 0 {
                break;
            }
            answer.extend_from_slice(&buffer[..read as usize]);
            if answer.len() > MOST {
                return Err("the answer is far too large".into());
            }
        }
        Ok((status, answer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_is_for_this_pc_only() {
        let a = Address::parse("http://localhost:11434/v1/").unwrap();
        assert_eq!((a.port, a.path.as_str(), a.is_here()), (11434, "/v1", true));
        assert!(Address::parse("http://[::1]:80/v1").unwrap().is_here());
        assert!(!Address::parse("https://models.example/v1")
            .unwrap()
            .is_here());
        // Names that only look local.
        for bad in [
            "http://models.example/v1",
            "http://localhost.example/v1",
            "http://localhost@example.com/v1",
            "http://127.0.0.1.example.com",
            "ftp://localhost",
            "localhost:80",
        ] {
            assert!(Address::parse(bad).is_err(), "{bad}");
        }
    }
}
