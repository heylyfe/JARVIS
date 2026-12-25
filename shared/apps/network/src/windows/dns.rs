use std::ffi::c_void;
use std::ptr;

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::NetworkManagement::Dns::{
    DnsFreeRecordList, DnsQuery_W, DNS_QUERY_BYPASS_CACHE, DNS_QUERY_NO_HOSTS_FILE, DNS_RECORDA,
    DNS_TYPE_A,
};

use crate::DnsProbe;

#[link(name = "dnsapi")]
extern "system" {
    fn DnsRecordListFree(
        record_list: *mut c_void,
        free_type: windows::Win32::NetworkManagement::Dns::DNS_FREE_TYPE,
    );
}

pub(super) fn probe(name: &str) -> DnsProbe {
    let wide = name.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let mut records = ptr::null_mut::<DNS_RECORDA>();
    let status = unsafe {
        DnsQuery_W(
            PCWSTR(wide.as_ptr()),
            DNS_TYPE_A,
            DNS_QUERY_BYPASS_CACHE | DNS_QUERY_NO_HOSTS_FILE,
            None,
            &mut records,
            None,
        )
    };
    let _records = DnsRecords(records);
    if status == ERROR_SUCCESS {
        DnsProbe::success(name)
    } else {
        DnsProbe::failed(name, status.0)
    }
}

struct DnsRecords(*mut DNS_RECORDA);

impl Drop for DnsRecords {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { DnsRecordListFree(self.0.cast(), DnsFreeRecordList) };
        }
    }
}
