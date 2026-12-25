use crate::MeteredStatus;

pub(crate) const NETWORK_COST_UNRESTRICTED: i32 = 1;
pub(crate) const NETWORK_COST_FIXED: i32 = 2;
pub(crate) const NETWORK_COST_VARIABLE: i32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ConnectionCostSample {
    pub network_cost: i32,
    pub roaming: bool,
    pub over_data_limit: bool,
    pub approaching_data_limit: bool,
    pub background_data_restricted: bool,
}

impl ConnectionCostSample {
    #[cfg(test)]
    pub(crate) fn new(network_cost: i32) -> Self {
        Self {
            network_cost,
            roaming: false,
            over_data_limit: false,
            approaching_data_limit: false,
            background_data_restricted: false,
        }
    }
}

pub(crate) fn classify_connection_cost(sample: ConnectionCostSample) -> MeteredStatus {
    if sample.roaming
        || sample.over_data_limit
        || sample.approaching_data_limit
        || sample.background_data_restricted
        || matches!(
            sample.network_cost,
            NETWORK_COST_FIXED | NETWORK_COST_VARIABLE
        )
    {
        return MeteredStatus::Metered;
    }
    if sample.network_cost == NETWORK_COST_UNRESTRICTED {
        MeteredStatus::Unmetered
    } else {
        MeteredStatus::Unknown
    }
}

pub(crate) fn combine_connection_costs(
    statuses: impl IntoIterator<Item = MeteredStatus>,
) -> MeteredStatus {
    let mut saw_status = false;
    let mut unknown = false;
    for status in statuses {
        saw_status = true;
        match status {
            MeteredStatus::Metered => return MeteredStatus::Metered,
            MeteredStatus::Unknown => unknown = true,
            MeteredStatus::Unmetered => {}
        }
    }
    if !saw_status || unknown {
        MeteredStatus::Unknown
    } else {
        MeteredStatus::Unmetered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fully_unrestricted_cost_is_unmetered() {
        assert_eq!(
            classify_connection_cost(ConnectionCostSample::new(NETWORK_COST_UNRESTRICTED)),
            MeteredStatus::Unmetered
        );
        assert_eq!(
            classify_connection_cost(ConnectionCostSample::new(NETWORK_COST_FIXED)),
            MeteredStatus::Metered
        );
        assert_eq!(
            classify_connection_cost(ConnectionCostSample::new(NETWORK_COST_VARIABLE)),
            MeteredStatus::Metered
        );
        assert_eq!(
            classify_connection_cost(ConnectionCostSample::new(0)),
            MeteredStatus::Unknown
        );
        assert_eq!(
            classify_connection_cost(ConnectionCostSample::new(99)),
            MeteredStatus::Unknown
        );
    }

    #[test]
    fn every_restricted_flag_defers_even_with_an_unrestricted_plan() {
        let unrestricted = ConnectionCostSample::new(NETWORK_COST_UNRESTRICTED);
        assert_eq!(
            classify_connection_cost(ConnectionCostSample {
                roaming: true,
                ..unrestricted
            }),
            MeteredStatus::Metered
        );
        assert_eq!(
            classify_connection_cost(ConnectionCostSample {
                over_data_limit: true,
                ..unrestricted
            }),
            MeteredStatus::Metered
        );
        assert_eq!(
            classify_connection_cost(ConnectionCostSample {
                approaching_data_limit: true,
                ..unrestricted
            }),
            MeteredStatus::Metered
        );
        assert_eq!(
            classify_connection_cost(ConnectionCostSample {
                background_data_restricted: true,
                ..unrestricted
            }),
            MeteredStatus::Metered
        );
    }

    #[test]
    fn multiple_profiles_fail_closed() {
        assert_eq!(combine_connection_costs(Vec::new()), MeteredStatus::Unknown);
        assert_eq!(
            combine_connection_costs([MeteredStatus::Unmetered]),
            MeteredStatus::Unmetered
        );
        assert_eq!(
            combine_connection_costs([MeteredStatus::Unmetered, MeteredStatus::Unknown]),
            MeteredStatus::Unknown
        );
        assert_eq!(
            combine_connection_costs([MeteredStatus::Unknown, MeteredStatus::Metered]),
            MeteredStatus::Metered
        );
    }
}
