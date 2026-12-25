//! One encrypted question and its answer, through Windows' own WinHTTP: its
//! certificates, its proxy settings, and nothing of ours to keep safe.

use design_tokens::ui::win32::wide;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Networking::WinHttp as http;

/// Far more than a real answer, which is a few kilobytes.
const MOST: usize = 1 << 20;
const TIMEOUT: i32 = 10_000;

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            http::WinHttpCloseHandle(self.0);
        }
    }
}

fn opened(handle: *mut c_void, operation: &str) -> Result<Handle, String> {
    if handle.is_null() {
        return Err(failed(operation));
    }
    Ok(Handle(handle))
}

fn worked(result: i32, operation: &str) -> Result<(), String> {
    if result == 0 {
        return Err(failed(operation));
    }
    Ok(())
}

fn failed(operation: &str) -> String {
    connection_error(operation, std::io::Error::last_os_error())
}

fn connection_error(operation: &str, error: std::io::Error) -> String {
    format!("No connection ({operation} failed: {error})")
}

pub fn get(host: &str, path: &str) -> Result<String, String> {
    let (agent, host, verb, path) = (wide("Weather"), wide(host), wide("GET"), wide(path));
    unsafe {
        let session = opened(
            http::WinHttpOpen(
                agent.as_ptr(),
                http::WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            ),
            "WinHttpOpen",
        )?;
        worked(
            http::WinHttpSetTimeouts(session.0, TIMEOUT, TIMEOUT, TIMEOUT, TIMEOUT),
            "WinHttpSetTimeouts",
        )?;
        let port = http::INTERNET_DEFAULT_HTTPS_PORT;
        let server = opened(
            http::WinHttpConnect(session.0, host.as_ptr(), port, 0),
            "WinHttpConnect",
        )?;
        let request = opened(
            http::WinHttpOpenRequest(
                server.0,
                verb.as_ptr(),
                path.as_ptr(),
                null(),
                null(),
                null(),
                http::WINHTTP_FLAG_SECURE,
            ),
            "WinHttpOpenRequest",
        )?;
        worked(
            http::WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0),
            "WinHttpSendRequest",
        )?;
        worked(
            http::WinHttpReceiveResponse(request.0, null_mut()),
            "WinHttpReceiveResponse",
        )?;
        let (mut status, mut size) = (0u32, size_of::<u32>() as u32);
        worked(
            http::WinHttpQueryHeaders(
                request.0,
                http::WINHTTP_QUERY_STATUS_CODE | http::WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut status).cast(),
                &mut size,
                null_mut(),
            ),
            "WinHttpQueryHeaders",
        )?;
        match status {
            200 => {}
            429 => return Err("Free limit used up".into()),
            _ => return Err(format!("Open-Meteo error {status}")),
        }
        let mut answer = Vec::new();
        let mut part = [0u8; 8192];
        loop {
            let mut read = 0;
            worked(
                http::WinHttpReadData(
                    request.0,
                    part.as_mut_ptr().cast(),
                    part.len() as u32,
                    &mut read,
                ),
                "WinHttpReadData",
            )?;
            if read == 0 {
                break;
            }
            answer.extend_from_slice(&part[..read as usize]);
            if answer.len() > MOST {
                return Err("Unreadable answer".into());
            }
        }
        String::from_utf8(answer).map_err(|_| "Unreadable answer".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_errors_keep_the_failing_step_and_error_code() {
        let error = connection_error(
            "WinHttpConnect",
            std::io::Error::from_raw_os_error(12029),
        );
        assert!(error.starts_with("No connection"), "{error}");
        assert!(error.contains("WinHttpConnect"), "{error}");
        assert!(error.contains("12029"), "{error}");
    }
}
