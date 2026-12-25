use windows::Networking::Connectivity::{
    ConnectionProfile, NetworkConnectivityLevel, NetworkInformation,
};

use crate::cost::{classify_connection_cost, combine_connection_costs, ConnectionCostSample};
use crate::{DiagnosticError, MeteredStatus};

use super::{connectivity::ComGuard, hresult_error};

const MAX_CONNECTION_PROFILES: u32 = 256;

pub(super) fn collect() -> Result<MeteredStatus, DiagnosticError> {
    let _com = ComGuard::new()?;
    let profiles = NetworkInformation::GetConnectionProfiles()
        .map_err(|error| hresult_error("NetworkInformation.GetConnectionProfiles", error))?;
    let count = profiles
        .Size()
        .map_err(|error| hresult_error("ConnectionProfiles.Size", error))?;
    if count > MAX_CONNECTION_PROFILES {
        return Err(DiagnosticError::new(
            "ConnectionProfiles.Size",
            count,
            "connection profile count exceeds the safety limit",
        ));
    }
    let mut statuses = Vec::new();
    for index in 0..count {
        let profile = profiles
            .GetAt(index)
            .map_err(|error| hresult_error(&format!("ConnectionProfiles.GetAt({index})"), error))?;
        let level = profile.GetNetworkConnectivityLevel().map_err(|error| {
            hresult_error(
                &format!("ConnectionProfile.GetNetworkConnectivityLevel({index})"),
                error,
            )
        })?;
        if level != NetworkConnectivityLevel::InternetAccess
            && level != NetworkConnectivityLevel::ConstrainedInternetAccess
        {
            continue;
        }
        statuses.push(read_cost(&profile, index)?);
    }
    Ok(combine_connection_costs(statuses))
}

fn read_cost(profile: &ConnectionProfile, index: u32) -> Result<MeteredStatus, DiagnosticError> {
    let cost = profile.GetConnectionCost().map_err(|error| {
        hresult_error(
            &format!("ConnectionProfile.GetConnectionCost({index})"),
            error,
        )
    })?;
    let network_cost = cost.NetworkCostType().map_err(|error| {
        hresult_error(&format!("ConnectionCost.NetworkCostType({index})"), error)
    })?;
    let sample = ConnectionCostSample {
        network_cost: network_cost.0,
        roaming: cost
            .Roaming()
            .map_err(|error| hresult_error(&format!("ConnectionCost.Roaming({index})"), error))?,
        over_data_limit: cost.OverDataLimit().map_err(|error| {
            hresult_error(&format!("ConnectionCost.OverDataLimit({index})"), error)
        })?,
        approaching_data_limit: cost.ApproachingDataLimit().map_err(|error| {
            hresult_error(
                &format!("ConnectionCost.ApproachingDataLimit({index})"),
                error,
            )
        })?,
        background_data_restricted: cost.BackgroundDataUsageRestricted().map_err(|error| {
            hresult_error(
                &format!("ConnectionCost.BackgroundDataUsageRestricted({index})"),
                error,
            )
        })?,
    };
    Ok(classify_connection_cost(sample))
}
