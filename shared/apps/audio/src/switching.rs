use crate::{DeviceId, DeviceSnapshot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchDirection {
    Next,
    Previous,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputFavorites {
    ids: Vec<DeviceId>,
}

impl OutputFavorites {
    pub fn new(ids: Vec<DeviceId>) -> Self {
        let mut unique = Vec::with_capacity(ids.len());
        for id in ids {
            if !unique.contains(&id) {
                unique.push(id);
            }
        }
        Self { ids: unique }
    }

    pub fn ids(&self) -> &[DeviceId] {
        &self.ids
    }

    pub fn next_active(
        &self,
        snapshot: &DeviceSnapshot,
        current: Option<&DeviceId>,
        direction: SwitchDirection,
    ) -> Option<DeviceId> {
        let len = self.ids.len();
        if len == 0 {
            return None;
        }
        let current = current.and_then(|current| self.ids.iter().position(|id| id == current));
        for offset in 0..len {
            let index = match (current, direction) {
                (Some(current), SwitchDirection::Next) => (current + 1 + offset) % len,
                (Some(current), SwitchDirection::Previous) => (current + len - 1 - offset) % len,
                (None, SwitchDirection::Next) => offset,
                (None, SwitchDirection::Previous) => len - 1 - offset,
            };
            let id = &self.ids[index];
            if snapshot
                .devices
                .iter()
                .any(|device| &device.id == id && device.state.is_active())
            {
                return Some(id.clone());
            }
        }
        None
    }
}
