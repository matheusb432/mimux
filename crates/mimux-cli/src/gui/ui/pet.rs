use std::path::PathBuf;

use mimux_client::local_server::pet_control;
use mimux_wire::pet::{
    Attachment, DeskRequest, DeskSettings, FloorChoice, PetLook, Scale, WalkingChoice, WidgetStyle,
};

#[derive(Clone, Copy)]
pub(super) enum Field {
    Visible,
    Size,
    Look,
    FloorBottom,
    ChooseFloor,
    WalkDefault,
    WalkScreen,
    ChooseWalk,
    ResetPet,
    UsageVisible,
    UsageStyle,
    UsageSize,
    UsageFiveHour,
    UsageAttachment,
    ResetUsage,
}

impl Field {
    pub(super) const ALL: [Self; 15] = [
        Self::Visible,
        Self::Size,
        Self::Look,
        Self::FloorBottom,
        Self::ChooseFloor,
        Self::WalkDefault,
        Self::WalkScreen,
        Self::ChooseWalk,
        Self::ResetPet,
        Self::UsageVisible,
        Self::UsageStyle,
        Self::UsageSize,
        Self::UsageFiveHour,
        Self::UsageAttachment,
        Self::ResetUsage,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Visible => "Pet visible",
            Self::Size => "Pet size",
            Self::Look => "Pet look",
            Self::FloorBottom => "Floor: bottom",
            Self::ChooseFloor => "Floor: pick",
            Self::WalkDefault => "Walk: default range",
            Self::WalkScreen => "Walk: screen",
            Self::ChooseWalk => "Walk: pick range",
            Self::ResetPet => "Recenter pet",
            Self::UsageVisible => "Widget visible",
            Self::UsageStyle => "Widget look",
            Self::UsageSize => "Widget size",
            Self::UsageFiveHour => "Widget 5-hour window",
            Self::UsageAttachment => "Widget sits",
            Self::ResetUsage => "Reset widget",
        }
    }

    pub(super) fn is_choice(self) -> bool {
        matches!(
            self,
            Self::Visible
                | Self::Size
                | Self::Look
                | Self::UsageVisible
                | Self::UsageStyle
                | Self::UsageSize
                | Self::UsageFiveHour
                | Self::UsageAttachment
        )
    }

    pub(super) fn value(self, settings: &DeskSettings) -> String {
        let on_off = |on| if on { "Shown" } else { "Hidden" };
        let selected = |yes| if yes { "Selected" } else { "Apply" };
        match self {
            Self::Visible => on_off(settings.is_pet_visible).to_owned(),
            Self::Size => settings.scale.label().to_owned(),
            Self::Look => settings.look.label().to_owned(),
            Self::FloorBottom => selected(settings.floor == FloorChoice::ScreenBottom).to_owned(),
            Self::ChooseFloor => if settings.floor == FloorChoice::Picked {
                "Picked"
            } else {
                "Pick"
            }
            .to_owned(),
            Self::ChooseWalk => if settings.walking == WalkingChoice::Picked {
                "Picked"
            } else {
                "Pick"
            }
            .to_owned(),
            Self::WalkDefault => {
                selected(settings.walking == WalkingChoice::DefaultWidth).to_owned()
            }
            Self::WalkScreen => selected(settings.walking == WalkingChoice::WholeScreen).to_owned(),
            Self::ResetPet | Self::ResetUsage => "Reset".to_owned(),
            Self::UsageVisible => on_off(settings.is_usage_visible).to_owned(),
            Self::UsageStyle => settings.usage_style.label().to_owned(),
            Self::UsageSize => settings.usage_scale.label(),
            Self::UsageFiveHour => on_off(settings.is_usage_five_hour_shown).to_owned(),
            Self::UsageAttachment => match settings.usage_attachment {
                Attachment::Free => "Free",
                Attachment::PetFeet => "At feet",
            }
            .to_owned(),
        }
    }

    fn request(self, settings: &DeskSettings, forward: bool) -> Option<DeskRequest> {
        Some(match self {
            Self::Visible => DeskRequest::SetPetVisible {
                is_visible: !settings.is_pet_visible,
            },
            Self::Size => DeskRequest::SetScale {
                scale: super::cycle(&Scale::ALL, Some(&settings.scale), forward)?,
            },
            Self::Look => DeskRequest::SetLook {
                look: super::cycle(&PetLook::ALL, Some(&settings.look), forward)?,
            },
            Self::FloorBottom => DeskRequest::FloorBottom,
            Self::ChooseFloor => DeskRequest::ChooseFloor,
            Self::WalkDefault => DeskRequest::WalkDefaultWidth,
            Self::WalkScreen => DeskRequest::WalkScreen,
            Self::ChooseWalk => DeskRequest::ChooseWalkRange,
            Self::ResetPet => DeskRequest::ResetPetPosition,
            Self::UsageVisible => DeskRequest::SetUsageVisible {
                is_visible: !settings.is_usage_visible,
            },
            Self::UsageStyle => DeskRequest::SetUsageStyle {
                style: super::cycle(&WidgetStyle::ALL, Some(&settings.usage_style), forward)?,
            },
            Self::UsageSize => DeskRequest::SetUsageScale {
                scale: if forward {
                    settings.usage_scale.larger()?
                } else {
                    settings.usage_scale.smaller()?
                },
            },
            Self::UsageFiveHour => DeskRequest::SetUsageFiveHourShown {
                is_shown: !settings.is_usage_five_hour_shown,
            },
            Self::UsageAttachment => DeskRequest::SetUsageAttachment {
                attachment: match settings.usage_attachment {
                    Attachment::Free => Attachment::PetFeet,
                    Attachment::PetFeet => Attachment::Free,
                },
            },
            Self::ResetUsage => DeskRequest::ResetUsagePosition,
        })
    }
}

pub(super) struct PetSection {
    runtime: Option<PathBuf>,
    pub(super) settings: Option<DeskSettings>,
    /// Whether a running Mimo waits for a monitor to wake, so he publishes no settings yet.
    pub(super) is_waiting_for_monitor: bool,
    pub(super) failure: Option<String>,
}

impl PetSection {
    pub(super) fn new(runtime: Option<PathBuf>) -> Self {
        Self {
            runtime,
            settings: None,
            is_waiting_for_monitor: false,
            failure: None,
        }
    }

    pub(super) fn refresh(&mut self) -> bool {
        let (settings, failure) = match self.runtime.as_deref().map(pet_control::read_settings) {
            Some(Ok(settings)) => (settings, None),
            Some(Err(error)) => (None, Some(format!("{error:#}"))),
            None => (
                None,
                Some("The desktop runtime directory is unavailable.".to_owned()),
            ),
        };
        let is_waiting_for_monitor = settings.is_none()
            && failure.is_none()
            && self.runtime.as_deref().is_some_and(|runtime| {
                pet_control::is_waiting_for_monitor(runtime).unwrap_or(false)
            });
        let changed = settings != self.settings
            || is_waiting_for_monitor != self.is_waiting_for_monitor
            || failure != self.failure;
        self.settings = settings;
        self.is_waiting_for_monitor = is_waiting_for_monitor;
        self.failure = failure;
        changed
    }

    pub(super) fn apply(
        &mut self,
        row: usize,
        forward: bool,
        activate: bool,
    ) -> anyhow::Result<()> {
        let Some(field) = Field::ALL.get(row).copied() else {
            return Ok(());
        };
        if !field.is_choice() && !activate {
            return Ok(());
        }
        anyhow::ensure!(
            self.settings.is_some() || !self.is_waiting_for_monitor,
            pet_control::MONITOR_WAKE_NOTICE
        );
        let settings = self
            .settings
            .as_ref()
            .ok_or(pet_control::SendRequestError::NotRunning)?;
        let runtime = self
            .runtime
            .as_deref()
            .ok_or(pet_control::SendRequestError::NotRunning)?;
        if let Some(request) = field.request(settings, forward) {
            pet_control::send_request(runtime, request)?;
            self.settings = Some(settings.clone().after(request));
        }
        Ok(())
    }
}
