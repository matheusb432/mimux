use std::collections::HashSet;

use mimux_models::{
    TerminalActionId,
    terminal_controls::{
        TerminalControlAppearance, TerminalControlAppearanceCatalog,
        TerminalControlAppearanceRevision, TerminalControlFrame, TerminalControlOpacityBehavior,
        TerminalControlPlacement, TerminalControlPoint, TerminalControlTarget,
        TerminalControlVariant, TerminalControlVariants, TerminalControlWidget, TerminalControls,
        TerminalControlsCatalog, TerminalControlsCatalogRead, TerminalControlsChanges,
        TerminalControlsId, TerminalControlsRevision, TerminalControlsTitle,
    },
    unknown_entries::UnknownEntries,
};

use super::unknown_kinds::KindRead;
use crate::{grpc::DecodeModelError, pb};

/// Whether a decoder rejects a control target of a kind this build does not know, as request
/// decoders do, or leaves it out, as the list responses a client reads do.
#[derive(Clone, Copy)]
enum UnknownTargets {
    Reject,
    Skip,
}

fn read_widget_target(widget: &str) -> KindRead<TerminalControlTarget> {
    TerminalControlWidget::try_from(widget).map_or(
        KindRead::Unknown(DecodeModelError::InvalidField("widget")),
        |widget| KindRead::Known(TerminalControlTarget::Widget(widget)),
    )
}

fn decode_action_target(id: i64) -> Result<TerminalControlTarget, DecodeModelError> {
    TerminalActionId::try_new(id)
        .map(TerminalControlTarget::Action)
        .map_err(|_| DecodeModelError::InvalidField("terminal_action_id"))
}

fn read_placement_target(
    target: Option<pb::terminal_control_placement::Target>,
) -> Result<KindRead<TerminalControlTarget>, DecodeModelError> {
    match target {
        Some(pb::terminal_control_placement::Target::Widget(widget)) => {
            Ok(read_widget_target(&widget))
        }
        Some(pb::terminal_control_placement::Target::TerminalActionId(id)) => {
            decode_action_target(id).map(KindRead::Known)
        }
        // Protobuf decodes a oneof field this build does not know as an absent value.
        None => Ok(KindRead::Unknown(DecodeModelError::MissingField("target"))),
    }
}

fn read_appearance_target(
    target: Option<pb::terminal_control_appearance::Target>,
) -> Result<KindRead<TerminalControlTarget>, DecodeModelError> {
    match target {
        Some(pb::terminal_control_appearance::Target::Widget(widget)) => {
            Ok(read_widget_target(&widget))
        }
        Some(pb::terminal_control_appearance::Target::TerminalActionId(id)) => {
            decode_action_target(id).map(KindRead::Known)
        }
        None => Ok(KindRead::Unknown(DecodeModelError::MissingField("target"))),
    }
}

impl From<TerminalControlOpacityBehavior> for pb::TerminalControlOpacityBehavior {
    fn from(value: TerminalControlOpacityBehavior) -> Self {
        match value {
            TerminalControlOpacityBehavior::Opaque => Self::Opaque,
            TerminalControlOpacityBehavior::TranslucentUntilInteraction => {
                Self::TranslucentUntilInteraction
            }
            TerminalControlOpacityBehavior::Translucent => Self::Translucent,
        }
    }
}

pub fn decode_terminal_control_opacity_behavior(
    value: i32,
) -> Result<TerminalControlOpacityBehavior, DecodeModelError> {
    match pb::TerminalControlOpacityBehavior::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("opacity_behavior"))?
    {
        pb::TerminalControlOpacityBehavior::Unspecified => {
            Err(DecodeModelError::UnknownEnum("opacity_behavior"))
        }
        pb::TerminalControlOpacityBehavior::Opaque => Ok(TerminalControlOpacityBehavior::Opaque),
        pb::TerminalControlOpacityBehavior::TranslucentUntilInteraction => {
            Ok(TerminalControlOpacityBehavior::TranslucentUntilInteraction)
        }
        pb::TerminalControlOpacityBehavior::Translucent => {
            Ok(TerminalControlOpacityBehavior::Translucent)
        }
    }
}

impl From<&TerminalControlAppearance> for pb::TerminalControlAppearance {
    fn from(appearance: &TerminalControlAppearance) -> Self {
        Self {
            target: Some(match appearance.target() {
                TerminalControlTarget::Widget(widget) => {
                    pb::terminal_control_appearance::Target::Widget(widget.id().to_owned())
                }
                TerminalControlTarget::Action(id) => {
                    pb::terminal_control_appearance::Target::TerminalActionId(*id.as_ref())
                }
            }),
            opacity_behavior: pb::TerminalControlOpacityBehavior::from(
                appearance.opacity_behavior(),
            ) as i32,
            revision: *appearance.revision().as_ref(),
        }
    }
}

fn read_control_appearance(
    appearance: pb::TerminalControlAppearance,
) -> Result<KindRead<TerminalControlAppearance>, DecodeModelError> {
    let target = match read_appearance_target(appearance.target)? {
        KindRead::Known(target) => target,
        KindRead::Unknown(error) => return Ok(KindRead::Unknown(error)),
    };
    if pb::TerminalControlOpacityBehavior::try_from(appearance.opacity_behavior).is_err() {
        return Ok(KindRead::Unknown(DecodeModelError::UnknownEnum(
            "opacity_behavior",
        )));
    }
    Ok(KindRead::Known(TerminalControlAppearance::new(
        target,
        decode_terminal_control_opacity_behavior(appearance.opacity_behavior)?,
        TerminalControlAppearanceRevision::try_new(appearance.revision)
            .map_err(|_| DecodeModelError::InvalidField("revision"))?,
    )))
}

impl TryFrom<pb::TerminalControlAppearance> for TerminalControlAppearance {
    type Error = DecodeModelError;

    fn try_from(appearance: pb::TerminalControlAppearance) -> Result<Self, Self::Error> {
        read_control_appearance(appearance)?.known()
    }
}

/// Leaves out an appearance whose target or opacity this build does not know; that control, if
/// shown, uses its default opacity.
impl TryFrom<pb::ListTerminalControlAppearancesResponse> for TerminalControlAppearanceCatalog {
    type Error = DecodeModelError;

    fn try_from(response: pb::ListTerminalControlAppearancesResponse) -> Result<Self, Self::Error> {
        let mut appearances = Vec::with_capacity(response.appearances.len());
        for appearance in response.appearances {
            appearances.extend(read_control_appearance(appearance)?.into_option());
        }
        Self::try_new(appearances).map_err(|_| DecodeModelError::InvalidField("appearances"))
    }
}

impl From<TerminalControlFrame> for pb::TerminalControlFrame {
    fn from(frame: TerminalControlFrame) -> Self {
        Self {
            width: frame.width(),
            height: frame.height(),
        }
    }
}
impl TryFrom<pb::TerminalControlFrame> for TerminalControlFrame {
    type Error = DecodeModelError;
    fn try_from(frame: pb::TerminalControlFrame) -> Result<Self, Self::Error> {
        Self::try_new(frame.width, frame.height)
            .map_err(|_| DecodeModelError::InvalidField("control_frame"))
    }
}
impl From<&TerminalControlVariant> for pb::TerminalControlVariant {
    fn from(variant: &TerminalControlVariant) -> Self {
        Self {
            viewport: Some(variant.viewport().into()),
            screen: Some(variant.screen().into()),
            placements: variant
                .placements()
                .iter()
                .map(|placement| pb::TerminalControlPlacement {
                    target: Some(match placement.target() {
                        TerminalControlTarget::Widget(widget) => {
                            pb::terminal_control_placement::Target::Widget(widget.id().to_owned())
                        }
                        TerminalControlTarget::Action(id) => {
                            pb::terminal_control_placement::Target::TerminalActionId(*id.as_ref())
                        }
                    }),
                    x: placement.point().x(),
                    y: placement.point().y(),
                })
                .collect(),
        }
    }
}
impl TryFrom<pb::TerminalControlVariant> for TerminalControlVariant {
    type Error = DecodeModelError;
    fn try_from(variant: pb::TerminalControlVariant) -> Result<Self, Self::Error> {
        decode_control_variant(variant, UnknownTargets::Reject).map(|(variant, _)| variant)
    }
}

fn decode_control_variant(
    variant: pb::TerminalControlVariant,
    unknown_targets: UnknownTargets,
) -> Result<(TerminalControlVariant, UnknownEntries), DecodeModelError> {
    let mut placements = Vec::with_capacity(variant.placements.len());
    let mut unknown_entries = UnknownEntries::Absent;
    for placement in variant.placements {
        let target = match (read_placement_target(placement.target)?, unknown_targets) {
            (KindRead::Known(target), _) => target,
            (KindRead::Unknown(error), UnknownTargets::Reject) => return Err(error),
            (KindRead::Unknown(_), UnknownTargets::Skip) => {
                unknown_entries = UnknownEntries::LeftOut;
                continue;
            }
        };
        placements.push(TerminalControlPlacement::new(
            target,
            TerminalControlPoint::try_new(placement.x, placement.y)
                .map_err(|_| DecodeModelError::InvalidField("position"))?,
        ));
    }
    let variant = TerminalControlVariant::try_new(
        variant
            .viewport
            .ok_or(DecodeModelError::MissingField("viewport"))?
            .try_into()?,
        variant
            .screen
            .ok_or(DecodeModelError::MissingField("screen"))?
            .try_into()?,
        placements,
    )
    .map_err(|_| DecodeModelError::InvalidField("placements"))?;
    Ok((variant, unknown_entries))
}
impl From<&TerminalControlVariants> for pb::TerminalControlVariants {
    fn from(variants: &TerminalControlVariants) -> Self {
        Self {
            keyboard_hidden: Some(variants.variant(false).into()),
            keyboard_shown: Some(variants.variant(true).into()),
        }
    }
}
impl TryFrom<pb::TerminalControlVariants> for TerminalControlVariants {
    type Error = DecodeModelError;
    fn try_from(variants: pb::TerminalControlVariants) -> Result<Self, Self::Error> {
        decode_control_variants(variants, UnknownTargets::Reject).map(|(variants, _)| variants)
    }
}

fn decode_control_variants(
    variants: pb::TerminalControlVariants,
    unknown_targets: UnknownTargets,
) -> Result<(TerminalControlVariants, UnknownEntries), DecodeModelError> {
    let (keyboard_hidden, hidden_unknown_entries) = decode_control_variant(
        variants
            .keyboard_hidden
            .ok_or(DecodeModelError::MissingField("keyboard_hidden"))?,
        unknown_targets,
    )?;
    let (keyboard_shown, shown_unknown_entries) = decode_control_variant(
        variants
            .keyboard_shown
            .ok_or(DecodeModelError::MissingField("keyboard_shown"))?,
        unknown_targets,
    )?;
    Ok((
        TerminalControlVariants::new(keyboard_hidden, keyboard_shown),
        hidden_unknown_entries.or(shown_unknown_entries),
    ))
}
impl From<&TerminalControls> for pb::TerminalControls {
    fn from(controls: &TerminalControls) -> Self {
        Self {
            terminal_controls_id: *controls.id().as_ref(),
            title: controls.title().to_string(),
            revision: *controls.revision().as_ref(),
            variants: Some(controls.variants().into()),
        }
    }
}
impl TryFrom<pb::TerminalControls> for TerminalControls {
    type Error = DecodeModelError;
    fn try_from(controls: pb::TerminalControls) -> Result<Self, Self::Error> {
        decode_controls(controls, UnknownTargets::Reject).map(|(controls, _)| controls)
    }
}

fn decode_controls(
    controls: pb::TerminalControls,
    unknown_targets: UnknownTargets,
) -> Result<(TerminalControls, UnknownEntries), DecodeModelError> {
    let id = TerminalControlsId::try_new(controls.terminal_controls_id)
        .map_err(|_| DecodeModelError::InvalidField("terminal_controls_id"))?;
    let title = TerminalControlsTitle::try_new(controls.title)
        .map_err(|_| DecodeModelError::InvalidField("title"))?;
    let revision = TerminalControlsRevision::try_new(controls.revision)
        .map_err(|_| DecodeModelError::InvalidField("revision"))?;
    let (variants, unknown_entries) = decode_control_variants(
        controls
            .variants
            .ok_or(DecodeModelError::MissingField("variants"))?,
        unknown_targets,
    )?;
    Ok((
        TerminalControls::new(id, title, revision, variants),
        unknown_entries,
    ))
}

/// Leaves out each placed control whose kind this build does not know, such as a newer widget,
/// and records which arrangements it left controls out of.
impl TryFrom<pb::ListTerminalControlsResponse> for TerminalControlsCatalogRead {
    type Error = DecodeModelError;

    fn try_from(response: pb::ListTerminalControlsResponse) -> Result<Self, Self::Error> {
        let mut controls = Vec::with_capacity(response.controls.len());
        let mut with_unknown_entries = HashSet::new();
        for listed in response.controls {
            let (listed, unknown_entries) = decode_controls(listed, UnknownTargets::Skip)?;
            if !unknown_entries.allows_saving() {
                with_unknown_entries.insert(listed.id());
            }
            controls.push(listed);
        }
        let catalog = TerminalControlsCatalog::try_new(controls)
            .map_err(|_| DecodeModelError::InvalidField("controls"))?;
        Ok(Self::new(catalog, with_unknown_entries))
    }
}
impl From<&TerminalControlsChanges> for pb::TerminalControlsChanges {
    fn from(changes: &TerminalControlsChanges) -> Self {
        Self {
            title: changes
                .title
                .as_ref()
                .map(ToString::to_string)
                .into_option(),
            variants: changes.variants.as_ref().map(Into::into).into_option(),
        }
    }
}
impl TryFrom<pb::TerminalControlsChanges> for TerminalControlsChanges {
    type Error = DecodeModelError;
    fn try_from(changes: pb::TerminalControlsChanges) -> Result<Self, Self::Error> {
        Ok(Self {
            title: changes
                .title
                .map(TerminalControlsTitle::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("title"))?
                .into(),
            variants: changes
                .variants
                .map(TerminalControlVariants::try_from)
                .transpose()?
                .into(),
        })
    }
}

#[cfg(test)]
mod tests;
