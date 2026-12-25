//! Windows backends: toast delivery through `Windows.UI.Notifications` and
//! presence through `SHQueryUserNotificationState`. Supported, documented
//! APIs only. Compile-checked in this repository; not yet run on real
//! hardware (see docs/notifications/DESIGN.md, owner tests).

use crate::delivery::{toast_tag, toast_xml, Delivery, DeliveryBackend, DeliveryError, Scheduled};
use crate::model::Source;
use crate::policy::{SystemPresence, SystemPresenceSource};
use windows::core::{Interface, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{DateTime, IReference, PropertyValue};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE,
    QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::UI::Notifications::{
    ScheduledToastNotification, ToastNotification, ToastNotificationManager, ToastNotifier,
};

/// Default AppUserModelID. Setup registers it per user under
/// `HKCU\Software\Classes\AppUserModelId\LyfeOS.Notifications` (reversible).
pub const DEFAULT_AUMID: &str = "LyfeOS.Notifications";

/// Seconds between 1601-01-01 (Windows epoch) and 1970-01-01.
const EPOCH_DIFF_SECS: i64 = 11_644_473_600;

/// Makes its notifier anew each time: one made before the thread became an STA
/// (opening a window with drag and drop or a dialog does that) cannot schedule
/// afterwards, "No such interface supported".
pub struct ToastBackend {
    aumid: HSTRING,
}

impl ToastBackend {
    pub fn new(aumid: &str) -> Result<Self, DeliveryError> {
        let backend = Self {
            aumid: HSTRING::from(aumid),
        };
        backend.notifier()?;
        Ok(backend)
    }

    fn notifier(&self) -> Result<ToastNotifier, DeliveryError> {
        ToastNotificationManager::CreateToastNotifierWithId(&self.aumid).map_err(err)
    }
}

impl DeliveryBackend for ToastBackend {
    fn show(&mut self, delivery: &Delivery<'_>) -> Result<(), DeliveryError> {
        let xml = XmlDocument::new().map_err(err)?;
        xml.LoadXml(&HSTRING::from(toast_xml(delivery)))
            .map_err(err)?;
        let toast = ToastNotification::CreateToastNotification(&xml).map_err(err)?;
        toast
            .SetTag(&HSTRING::from(toast_tag(delivery.id)))
            .map_err(err)?;
        toast
            .SetGroup(&HSTRING::from(delivery.notification.source.as_str()))
            .map_err(err)?;
        toast.SetSuppressPopup(!delivery.popup).map_err(err)?;
        if let Some(at) = delivery.notification.expires_at {
            let ticks = (at as i64 + EPOCH_DIFF_SECS) * 10_000_000;
            let value: IReference<DateTime> = PropertyValue::CreateDateTime(DateTime {
                universal_time: ticks,
            })
            .and_then(|v| v.cast())
            .map_err(err)?;
            toast.SetExpirationTime(&value).map_err(err)?;
        }
        self.notifier()?.Show(&toast).map_err(err)
    }

    fn withdraw(&mut self, id: u64, source: &Source) -> Result<(), DeliveryError> {
        ToastNotificationManager::History()
            .and_then(|h| {
                h.RemoveGroupedTagWithId(
                    &HSTRING::from(toast_tag(id)),
                    &HSTRING::from(source.as_str()),
                    &self.aumid,
                )
            })
            .map_err(err)
    }

    fn replace_schedule(&mut self, group: &str, items: &[Scheduled]) -> Result<(), DeliveryError> {
        let group = HSTRING::from(group);
        let notifier = self.notifier()?;
        let pending = notifier.GetScheduledToastNotifications().map_err(err)?;
        for index in 0..pending.Size().map_err(err)? {
            let toast = pending.GetAt(index).map_err(err)?;
            if toast.Group().map_err(err)? == group {
                notifier.RemoveFromSchedule(&toast).map_err(err)?;
            }
        }
        for (index, item) in items.iter().enumerate() {
            let xml = XmlDocument::new().map_err(err)?;
            xml.LoadXml(&HSTRING::from(toast_xml(&Delivery {
                id: 0,
                notification: &item.notification,
                popup: true,
                thumbnail: None,
                silent: false,
            })))
            .map_err(err)?;
            let toast = ScheduledToastNotification::CreateScheduledToastNotification(
                &xml,
                DateTime {
                    universal_time: item.at_unix_ms as i64 * 10_000 + EPOCH_DIFF_SECS * 10_000_000,
                },
            )
            .map_err(err)?;
            toast
                .SetTag(&HSTRING::from(format!("s{index}")))
                .map_err(err)?;
            toast.SetGroup(&group).map_err(err)?;
            notifier.AddToSchedule(&toast).map_err(err)?;
        }
        Ok(())
    }
}

/// Reads `SHQueryUserNotificationState`. Errors count as `Available` so a
/// failing query never hides a notification forever.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsPresence;

impl SystemPresenceSource for WindowsPresence {
    fn system_presence(&self) -> SystemPresence {
        // SAFETY: documented shell API with no arguments besides the out value
        // that the binding returns; no pointers are held after the call.
        #[allow(unsafe_code)]
        let state = unsafe { SHQueryUserNotificationState() };
        match state {
            Ok(s) if s == QUNS_NOT_PRESENT => SystemPresence::Away,
            Ok(s)
                if s == QUNS_BUSY
                    || s == QUNS_RUNNING_D3D_FULL_SCREEN
                    || s == QUNS_PRESENTATION_MODE =>
            {
                SystemPresence::Busy
            }
            Ok(s) if s == QUNS_QUIET_TIME => SystemPresence::WindowsQuietTime,
            _ => SystemPresence::Available,
        }
    }
}

fn err(error: windows::core::Error) -> DeliveryError {
    DeliveryError(error.message().to_string())
}
