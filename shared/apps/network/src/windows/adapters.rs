use std::ffi::CStr;
use std::mem::size_of;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::slice;

use windows::core::{PSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
use windows::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GAA_FLAG_INCLUDE_ALL_INTERFACES, GAA_FLAG_INCLUDE_GATEWAYS,
    IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL,
    IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::{
    IfOperStatusDormant, IfOperStatusDown, IfOperStatusLowerLayerDown, IfOperStatusNotPresent,
    IfOperStatusTesting, IfOperStatusUp,
};
use windows::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS,
};

use crate::{Adapter, AdapterKind, AdapterState, DiagnosticError};

use super::win32_error;

const INITIAL_BUFFER_SIZE: u32 = 15 * 1024;
const MAX_BUFFER_ATTEMPTS: usize = 5;

pub(super) fn collect() -> Result<Vec<Adapter>, DiagnosticError> {
    let mut size = INITIAL_BUFFER_SIZE;
    for _ in 0..MAX_BUFFER_ATTEMPTS {
        let words = (size as usize).div_ceil(size_of::<u64>());
        let mut buffer = vec![0u64; words];
        let status = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC.0 as u32,
                GAA_FLAG_INCLUDE_ALL_INTERFACES | GAA_FLAG_INCLUDE_GATEWAYS,
                None,
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
            )
        };
        if status == ERROR_SUCCESS.0 {
            return Ok(unsafe { parse_adapters(buffer.as_mut_ptr().cast()) });
        }
        if status != ERROR_BUFFER_OVERFLOW.0 {
            return Err(win32_error("GetAdaptersAddresses", status));
        }
    }
    Err(DiagnosticError::new(
        "GetAdaptersAddresses",
        ERROR_BUFFER_OVERFLOW.0,
        "adapter buffer size did not stabilize after five attempts",
    ))
}

unsafe fn parse_adapters(mut current: *mut IP_ADAPTER_ADDRESSES_LH) -> Vec<Adapter> {
    let mut adapters = Vec::new();
    while let Some(raw) = unsafe { current.as_ref() } {
        let mut adapter = Adapter::new(unsafe { string_from_pstr(raw.AdapterName) }, unsafe {
            string_from_pwstr(raw.FriendlyName)
        });
        adapter.description = unsafe { string_from_pwstr(raw.Description) };
        adapter.kind = match raw.IfType {
            IF_TYPE_ETHERNET_CSMACD => AdapterKind::Ethernet,
            IF_TYPE_IEEE80211 => AdapterKind::Wireless,
            IF_TYPE_TUNNEL => AdapterKind::Tunnel,
            IF_TYPE_SOFTWARE_LOOPBACK => AdapterKind::Loopback,
            other => AdapterKind::Other(other),
        };
        adapter.state = if raw.OperStatus == IfOperStatusUp {
            AdapterState::Up
        } else if raw.OperStatus == IfOperStatusDown {
            AdapterState::Down
        } else if raw.OperStatus == IfOperStatusTesting {
            AdapterState::Testing
        } else if raw.OperStatus == IfOperStatusDormant {
            AdapterState::Dormant
        } else if raw.OperStatus == IfOperStatusNotPresent {
            AdapterState::NotPresent
        } else if raw.OperStatus == IfOperStatusLowerLayerDown {
            AdapterState::LowerLayerDown
        } else {
            AdapterState::Unknown
        };
        adapter.mtu = (raw.Mtu != 0).then_some(raw.Mtu);
        adapter.transmit_link_speed_bps =
            (raw.TransmitLinkSpeed != 0).then_some(raw.TransmitLinkSpeed);
        adapter.receive_link_speed_bps =
            (raw.ReceiveLinkSpeed != 0).then_some(raw.ReceiveLinkSpeed);
        adapter.addresses = unsafe {
            collect_addresses(
                raw.FirstUnicastAddress,
                |node| node.Next,
                |node| &node.Address,
            )
        };
        adapter.gateways = unsafe {
            collect_addresses(
                raw.FirstGatewayAddress,
                |node| node.Next,
                |node| &node.Address,
            )
        };
        adapter.dns_servers = unsafe {
            collect_addresses(
                raw.FirstDnsServerAddress,
                |node| node.Next,
                |node| &node.Address,
            )
        };
        adapters.push(adapter);
        current = raw.Next;
    }
    adapters
}

unsafe fn collect_addresses<T>(
    mut current: *mut T,
    next: fn(&T) -> *mut T,
    address: for<'a> fn(&'a T) -> &'a SOCKET_ADDRESS,
) -> Vec<IpAddr> {
    let mut addresses = Vec::new();
    while let Some(node) = unsafe { current.as_ref() } {
        if let Some(ip) = unsafe { socket_address_to_ip(address(node)) } {
            addresses.push(ip);
        }
        current = next(node);
    }
    addresses
}

pub(super) unsafe fn socket_address_to_ip(address: &SOCKET_ADDRESS) -> Option<IpAddr> {
    if address.lpSockaddr.is_null() {
        return None;
    }
    let length = usize::try_from(address.iSockaddrLength).ok()?;
    let family = unsafe { (*address.lpSockaddr).sa_family };
    if family == AF_INET && length >= size_of::<SOCKADDR_IN>() {
        let socket = unsafe { &*address.lpSockaddr.cast::<SOCKADDR_IN>() };
        let bytes = unsafe { socket.sin_addr.S_un.S_un_b };
        return Some(IpAddr::V4(Ipv4Addr::new(
            bytes.s_b1, bytes.s_b2, bytes.s_b3, bytes.s_b4,
        )));
    }
    if family == AF_INET6 && length >= size_of::<SOCKADDR_IN6>() {
        let socket = unsafe { &*address.lpSockaddr.cast::<SOCKADDR_IN6>() };
        let bytes = unsafe { socket.sin6_addr.u.Byte };
        return Some(IpAddr::V6(Ipv6Addr::from(bytes)));
    }
    None
}

unsafe fn string_from_pstr(value: PSTR) -> String {
    if value.0.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(value.0.cast()) }
        .to_string_lossy()
        .into_owned()
}

unsafe fn string_from_pwstr(value: PWSTR) -> String {
    if value.0.is_null() {
        return String::new();
    }
    let mut length = 0usize;
    while unsafe { *value.0.add(length) } != 0 {
        length += 1;
    }
    String::from_utf16_lossy(unsafe { slice::from_raw_parts(value.0, length) })
}
