use std::mem::size_of;
use std::net::{IpAddr, Ipv4Addr};
use std::ptr;
use std::time::Duration;

use windows::core::{Error, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_TIMEOUT, HANDLE};
#[cfg(target_pointer_width = "64")]
use windows::Win32::NetworkManagement::IpHelper::ICMP_ECHO_REPLY32;
use windows::Win32::NetworkManagement::IpHelper::{
    IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY, IP_REQ_TIMED_OUT, IP_SUCCESS,
};
use windows::Win32::Networking::WinSock::{
    FreeAddrInfoW, GetAddrInfoW, WSACleanup, WSAStartup, ADDRINFOW, AF_INET, SOCKET_ADDRESS,
    WSADATA,
};

use crate::{PingProbe, ProbeError, ProbeOutcome, ProbeReport, ProbeTarget, TargetError};

use super::adapters::{collect, socket_address_to_ip};

#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsPingProbe;

impl PingProbe for WindowsPingProbe {
    fn probe(
        &mut self,
        target: &ProbeTarget,
        timeout: Duration,
        payload: &[u8],
    ) -> Result<ProbeReport, ProbeError> {
        target.validate().map_err(probe_target_error)?;
        let request_size = u16::try_from(payload.len()).map_err(|_| {
            ProbeError::new(
                "ProbeTarget::validate",
                None,
                "ICMP payload exceeds 65535 bytes",
            )
        })?;
        let timeout_ms = u32::try_from(timeout.as_millis()).map_err(|_| {
            ProbeError::new(
                "ProbeTarget::validate",
                None,
                "ICMP timeout exceeds u32 milliseconds",
            )
        })?;
        if timeout_ms == 0 {
            return Err(ProbeError::new(
                "ProbeTarget::validate",
                None,
                "ICMP timeout must be at least one millisecond",
            ));
        }
        let reply_size = reply_struct_size()
            .checked_add(payload.len())
            .and_then(|size| size.checked_add(8))
            .ok_or_else(|| {
                ProbeError::new("IcmpSendEcho", None, "ICMP reply buffer size overflowed")
            })?;
        let reply_size = u32::try_from(reply_size).map_err(|_| {
            ProbeError::new("IcmpSendEcho", None, "ICMP reply buffer exceeds u32 size")
        })?;

        let _winsock = WinsockSession::new()?;
        let destination = resolve_ipv4(target)?;
        let icmp = IcmpHandle::new()?;
        let outcome = send_echo(
            icmp.0,
            destination,
            payload,
            request_size,
            reply_size,
            timeout_ms,
        )?;
        Ok(ProbeReport::new(outcome, Some(IpAddr::V4(destination))))
    }
}

fn resolve_ipv4(target: &ProbeTarget) -> Result<Ipv4Addr, ProbeError> {
    match target {
        ProbeTarget::Ip(IpAddr::V4(address)) => Ok(*address),
        ProbeTarget::Ip(IpAddr::V6(_)) => Err(probe_target_error(TargetError::Ipv6Unsupported)),
        ProbeTarget::Hostname(hostname) => resolve_hostname(hostname),
        ProbeTarget::Gateway { adapter_id } => resolve_gateway(adapter_id),
        ProbeTarget::PublicDns(provider) => Ok(provider.ipv4()),
    }
}

fn resolve_hostname(hostname: &str) -> Result<Ipv4Addr, ProbeError> {
    let wide = hostname.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let hints = ADDRINFOW {
        ai_family: AF_INET.0 as i32,
        ..ADDRINFOW::default()
    };
    let mut raw_result = ptr::null_mut::<ADDRINFOW>();
    let status = unsafe {
        GetAddrInfoW(
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            Some(&hints),
            &mut raw_result,
        )
    };
    let result = AddrInfoList(raw_result);
    if status != 0 {
        return Err(ProbeError::new(
            "GetAddrInfoW",
            Some(status as u32),
            "hostname resolution failed",
        ));
    }
    let first = unsafe { result.0.as_ref() }.ok_or_else(|| {
        ProbeError::new(
            "GetAddrInfoW",
            None,
            "hostname resolution returned no addresses",
        )
    })?;
    if first.ai_family != AF_INET.0 as i32 || first.ai_addr.is_null() {
        return Err(ProbeError::new(
            "GetAddrInfoW",
            None,
            "first resolved address is not IPv4",
        ));
    }
    let address_length = i32::try_from(first.ai_addrlen).map_err(|_| {
        ProbeError::new("GetAddrInfoW", None, "resolved address length exceeds i32")
    })?;
    let address = SOCKET_ADDRESS {
        lpSockaddr: first.ai_addr,
        iSockaddrLength: address_length,
    };
    match unsafe { socket_address_to_ip(&address) } {
        Some(IpAddr::V4(address)) => Ok(address),
        _ => Err(ProbeError::new(
            "GetAddrInfoW",
            None,
            "first resolved socket address is not valid IPv4",
        )),
    }
}

fn resolve_gateway(adapter_id: &str) -> Result<Ipv4Addr, ProbeError> {
    let adapters = collect()
        .map_err(|error| ProbeError::new(error.operation, Some(error.status), error.message))?;
    let adapter = adapters
        .iter()
        .find(|adapter| adapter.id == adapter_id)
        .ok_or_else(|| {
            ProbeError::new(
                "GetAdaptersAddresses",
                None,
                "the selected adapter ID was not found",
            )
        })?;
    if !adapter.is_up() {
        return Err(ProbeError::new(
            "GetAdaptersAddresses",
            None,
            "the selected adapter is not up",
        ));
    }
    let mut gateways = adapter
        .gateways
        .iter()
        .filter_map(|address| match address {
            IpAddr::V4(address) => Some(*address),
            IpAddr::V6(_) => None,
        })
        .collect::<Vec<_>>();
    gateways.sort_unstable();
    gateways.dedup();
    match gateways.as_slice() {
        [gateway] => Ok(*gateway),
        [] => Err(ProbeError::new(
            "GetAdaptersAddresses",
            None,
            "the selected adapter has no IPv4 gateway",
        )),
        _ => Err(ProbeError::new(
            "GetAdaptersAddresses",
            None,
            "the selected adapter has multiple IPv4 gateways; choose an explicit address",
        )),
    }
}

fn reply_struct_size() -> usize {
    #[cfg(target_pointer_width = "64")]
    let size = size_of::<ICMP_ECHO_REPLY>().max(size_of::<ICMP_ECHO_REPLY32>());
    #[cfg(target_pointer_width = "32")]
    let size = size_of::<ICMP_ECHO_REPLY>();
    size
}

fn reply_u32(bytes: &[u8], offset: usize) -> Result<u32, ProbeError> {
    let raw = bytes.get(offset..offset + 4).ok_or_else(|| {
        ProbeError::new(
            "ICMP_ECHO_REPLY",
            None,
            "ICMP reply buffer is shorter than its header",
        )
    })?;
    let array = raw.try_into().map_err(|_| {
        ProbeError::new(
            "ICMP_ECHO_REPLY",
            None,
            "ICMP reply header field is not four bytes",
        )
    })?;
    Ok(u32::from_ne_bytes(array))
}

fn send_echo(
    handle: HANDLE,
    destination: Ipv4Addr,
    payload: &[u8],
    request_size: u16,
    reply_size: u32,
    timeout_ms: u32,
) -> Result<ProbeOutcome, ProbeError> {
    let words = (reply_size as usize).div_ceil(size_of::<u64>());
    let mut buffer = vec![0_u64; words];
    let reply_count = unsafe {
        IcmpSendEcho(
            handle,
            u32::from_ne_bytes(destination.octets()),
            payload.as_ptr().cast(),
            request_size,
            None,
            buffer.as_mut_ptr().cast(),
            reply_size,
            timeout_ms,
        )
    };
    if reply_count == 0 {
        let status = unsafe { GetLastError() };
        if status == ERROR_TIMEOUT || status.0 == IP_REQ_TIMED_OUT {
            return Ok(ProbeOutcome::Timeout);
        }
        return Err(ProbeError::new(
            "IcmpSendEcho",
            Some(status.0),
            "ICMP echo failed",
        ));
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), reply_size as usize) };
    let status = reply_u32(bytes, 4)?;
    if status == IP_REQ_TIMED_OUT {
        return Ok(ProbeOutcome::Timeout);
    }
    if status != IP_SUCCESS {
        return Err(ProbeError::new(
            "ICMP_ECHO_REPLY",
            Some(status),
            "ICMP reply contained a non-success status",
        ));
    }
    let reply_address = Ipv4Addr::from(reply_u32(bytes, 0)?.to_ne_bytes());
    if reply_address != destination {
        return Err(ProbeError::new(
            "ICMP_ECHO_REPLY",
            Some(status),
            "ICMP reply address did not match the selected destination",
        ));
    }
    let round_trip_ms = reply_u32(bytes, 8)?;
    Ok(ProbeOutcome::Reply(Duration::from_millis(
        round_trip_ms as u64,
    )))
}

struct WinsockSession;

impl WinsockSession {
    fn new() -> Result<Self, ProbeError> {
        let mut data = WSADATA::default();
        let status = unsafe { WSAStartup(0x202, &mut data) };
        if status != 0 {
            return Err(ProbeError::new(
                "WSAStartup",
                Some(status as u32),
                "Winsock initialization failed",
            ));
        }
        Ok(Self)
    }
}

impl Drop for WinsockSession {
    fn drop(&mut self) {
        unsafe { WSACleanup() };
    }
}

struct IcmpHandle(HANDLE);

impl IcmpHandle {
    fn new() -> Result<Self, ProbeError> {
        let handle =
            unsafe { IcmpCreateFile() }.map_err(|error| windows_error("IcmpCreateFile", error))?;
        Ok(Self(handle))
    }
}

impl Drop for IcmpHandle {
    fn drop(&mut self) {
        let _ = unsafe { IcmpCloseHandle(self.0) };
    }
}

struct AddrInfoList(*mut ADDRINFOW);

impl Drop for AddrInfoList {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { FreeAddrInfoW(Some(self.0)) };
        }
    }
}

fn windows_error(operation: &str, error: Error) -> ProbeError {
    ProbeError::new(operation, Some(error.code().0 as u32), error.to_string())
}

fn probe_target_error(error: TargetError) -> ProbeError {
    ProbeError::new("ProbeTarget::validate", None, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::{reply_struct_size, reply_u32};

    #[test]
    fn reply_header_parser_uses_documented_offsets_and_checks_length() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0x0201_a8c0_u32.to_ne_bytes());
        bytes.extend_from_slice(&0_u32.to_ne_bytes());
        bytes.extend_from_slice(&42_u32.to_ne_bytes());

        assert!(reply_struct_size() >= bytes.len());
        assert_eq!(reply_u32(&bytes, 0).unwrap(), 0x0201_a8c0);
        assert_eq!(reply_u32(&bytes, 4).unwrap(), 0);
        assert_eq!(reply_u32(&bytes, 8).unwrap(), 42);
        assert!(reply_u32(&bytes[..8], 8).is_err());
    }
}
