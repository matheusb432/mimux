use mimux_models::{
    TerminalActionId,
    terminal_controls::{
        TerminalControlAppearance, TerminalControlAppearanceRevision, TerminalControlFrame,
        TerminalControlOpacityBehavior, TerminalControlPlacement, TerminalControlPoint,
        TerminalControlTarget, TerminalControlVariant, TerminalControlVariants,
        TerminalControlWidget, TerminalControls, TerminalControlsChanges, TerminalControlsId,
        TerminalControlsRevision, TerminalControlsTitle,
    },
};

use crate::{grpc::DecodeModelError, pb};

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

impl TryFrom<pb::TerminalControlAppearance> for TerminalControlAppearance {
    type Error = DecodeModelError;

    fn try_from(appearance: pb::TerminalControlAppearance) -> Result<Self, Self::Error> {
        let target = match appearance
            .target
            .ok_or(DecodeModelError::MissingField("target"))?
        {
            pb::terminal_control_appearance::Target::Widget(widget) => {
                TerminalControlTarget::Widget(
                    TerminalControlWidget::try_from(widget.as_str())
                        .map_err(|_| DecodeModelError::InvalidField("widget"))?,
                )
            }
            pb::terminal_control_appearance::Target::TerminalActionId(id) => {
                TerminalControlTarget::Action(
                    TerminalActionId::try_new(id)
                        .map_err(|_| DecodeModelError::InvalidField("terminal_action_id"))?,
                )
            }
        };
        Ok(Self::new(
            target,
            decode_terminal_control_opacity_behavior(appearance.opacity_behavior)?,
            TerminalControlAppearanceRevision::try_new(appearance.revision)
                .map_err(|_| DecodeModelError::InvalidField("revision"))?,
        ))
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
        let placements = variant
            .placements
            .into_iter()
            .map(|placement| {
                let target =
                    match placement
                        .target
                        .ok_or(DecodeModelError::MissingField("target"))?
                    {
                        pb::terminal_control_placement::Target::Widget(widget) => {
                            TerminalControlTarget::Widget(
                                TerminalControlWidget::try_from(widget.as_str())
                                    .map_err(|_| DecodeModelError::InvalidField("widget"))?,
                            )
                        }
                        pb::terminal_control_placement::Target::TerminalActionId(id) => {
                            TerminalControlTarget::Action(TerminalActionId::try_new(id).map_err(
                                |_| DecodeModelError::InvalidField("terminal_action_id"),
                            )?)
                        }
                    };
                Ok(TerminalControlPlacement::new(
                    target,
                    TerminalControlPoint::try_new(placement.x, placement.y)
                        .map_err(|_| DecodeModelError::InvalidField("position"))?,
                ))
            })
            .collect::<Result<Vec<_>, DecodeModelError>>()?;
        Self::try_new(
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
        .map_err(|_| DecodeModelError::InvalidField("placements"))
    }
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
        Ok(Self::new(
            variants
                .keyboard_hidden
                .ok_or(DecodeModelError::MissingField("keyboard_hidden"))?
                .try_into()?,
            variants
                .keyboard_shown
                .ok_or(DecodeModelError::MissingField("keyboard_shown"))?
                .try_into()?,
        ))
    }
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
        Ok(Self::new(
            TerminalControlsId::try_new(controls.terminal_controls_id)
                .map_err(|_| DecodeModelError::InvalidField("terminal_controls_id"))?,
            TerminalControlsTitle::try_new(controls.title)
                .map_err(|_| DecodeModelError::InvalidField("title"))?,
            TerminalControlsRevision::try_new(controls.revision)
                .map_err(|_| DecodeModelError::InvalidField("revision"))?,
            controls
                .variants
                .ok_or(DecodeModelError::MissingField("variants"))?
                .try_into()?,
        ))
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
