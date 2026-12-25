use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Networking::NetworkListManager::{INetworkListManager, NetworkListManager};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};

use crate::{Connectivity, DiagnosticError};

use super::hresult_error;

pub(super) fn collect() -> Result<Connectivity, DiagnosticError> {
    let _com = ComGuard::new()?;
    let manager: INetworkListManager =
        unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) }
            .map_err(|error| hresult_error("CoCreateInstance(NetworkListManager)", error))?;
    let connectivity = unsafe { manager.GetConnectivity() }
        .map_err(|error| hresult_error("INetworkListManager::GetConnectivity", error))?;
    Ok(Connectivity::new(connectivity.0 as u32))
}

pub(super) struct ComGuard {
    uninitialize: bool,
}

impl ComGuard {
    pub(super) fn new() -> Result<Self, DiagnosticError> {
        let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if result == RPC_E_CHANGED_MODE {
            return Ok(Self {
                uninitialize: false,
            });
        }
        result
            .ok()
            .map_err(|error| hresult_error("CoInitializeEx", error))?;
        Ok(Self { uninitialize: true })
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninitialize {
            unsafe { CoUninitialize() };
        }
    }
}
