use mimux_models::{
    TerminalActionId,
    terminal_controls::{
        TerminalControlAppearanceCatalog, TerminalControlTarget, TerminalControlVariants,
        TerminalControlWidget, TerminalControlsCatalogRead, TerminalControlsId,
    },
    unknown_entries::UnknownEntries,
};

use crate::{grpc::DecodeModelError, pb};

const OPACITY_UNKNOWN_TO_THIS_BUILD: i32 = 99;

fn frame() -> pb::TerminalControlFrame {
    pb::TerminalControlFrame {
        width: 400.0,
        height: 800.0,
    }
}

fn placement(
    target: Option<pb::terminal_control_placement::Target>,
) -> pb::TerminalControlPlacement {
    pb::TerminalControlPlacement {
        target,
        x: 10.0,
        y: 20.0,
    }
}

fn placed_widget(widget: &str) -> pb::TerminalControlPlacement {
    placement(Some(pb::terminal_control_placement::Target::Widget(
        widget.to_owned(),
    )))
}

fn variant(placements: Vec<pb::TerminalControlPlacement>) -> pb::TerminalControlVariant {
    pb::TerminalControlVariant {
        viewport: Some(frame()),
        screen: Some(frame()),
        placements,
    }
}

fn controls_id(value: i64) -> TerminalControlsId {
    TerminalControlsId::try_new(value).unwrap()
}

fn variants_with_unknown_placements() -> pb::TerminalControlVariants {
    pb::TerminalControlVariants {
        keyboard_hidden: Some(variant(vec![
            placed_widget("keyboard_dpad"),
            placed_widget("widget_from_a_newer_server"),
            placement(None),
            placement(Some(
                pb::terminal_control_placement::Target::TerminalActionId(4),
            )),
        ])),
        keyboard_shown: Some(variant(Vec::new())),
    }
}

#[test]
fn controls_list_leaves_out_placements_of_unknown_kinds() {
    let response = pb::ListTerminalControlsResponse {
        controls: vec![
            pb::TerminalControls {
                terminal_controls_id: 1,
                title: "Phone".to_owned(),
                revision: 1,
                variants: Some(variants_with_unknown_placements()),
            },
            pb::TerminalControls {
                terminal_controls_id: 2,
                title: "Tablet".to_owned(),
                revision: 1,
                variants: Some(pb::TerminalControlVariants {
                    keyboard_hidden: Some(variant(vec![placed_widget("keyboard_dpad")])),
                    keyboard_shown: Some(variant(Vec::new())),
                }),
            },
        ],
    };

    let read = TerminalControlsCatalogRead::try_from(response).unwrap();

    let targets = read.catalog()[0]
        .variants()
        .variant(false)
        .placements()
        .iter()
        .map(|placement| placement.target())
        .collect::<Vec<_>>();
    assert_eq!(
        targets,
        [
            TerminalControlTarget::Widget(TerminalControlWidget::KeyboardDpad),
            TerminalControlTarget::Action(TerminalActionId::try_new(4).unwrap()),
        ]
    );
    assert_eq!(
        read.unknown_entries(controls_id(1)),
        UnknownEntries::LeftOut
    );
    assert_eq!(read.unknown_entries(controls_id(2)), UnknownEntries::Absent);
}

#[test]
fn controls_decode_rejects_an_unknown_widget() {
    assert_eq!(
        TerminalControlVariants::try_from(variants_with_unknown_placements()),
        Err(DecodeModelError::InvalidField("widget"))
    );
}

fn appearance(
    target: Option<pb::terminal_control_appearance::Target>,
    opacity_behavior: i32,
) -> pb::TerminalControlAppearance {
    pb::TerminalControlAppearance {
        target,
        opacity_behavior,
        revision: 1,
    }
}

#[test]
fn appearance_list_leaves_out_unknown_targets_and_opacities() {
    use pb::terminal_control_appearance::Target;
    let opaque = pb::TerminalControlOpacityBehavior::Opaque.into();
    let response = pb::ListTerminalControlAppearancesResponse {
        appearances: vec![
            appearance(Some(Target::Widget("keyboard_dpad".to_owned())), opaque),
            appearance(
                Some(Target::Widget("widget_from_a_newer_server".to_owned())),
                opaque,
            ),
            appearance(None, opaque),
            appearance(
                Some(Target::TerminalActionId(3)),
                OPACITY_UNKNOWN_TO_THIS_BUILD,
            ),
            appearance(Some(Target::TerminalActionId(4)), opaque),
        ],
    };

    let catalog = TerminalControlAppearanceCatalog::try_from(response).unwrap();

    let targets = catalog
        .iter()
        .map(|appearance| appearance.target())
        .collect::<Vec<_>>();
    assert_eq!(
        targets,
        [
            TerminalControlTarget::Widget(TerminalControlWidget::KeyboardDpad),
            TerminalControlTarget::Action(TerminalActionId::try_new(4).unwrap()),
        ]
    );
}
