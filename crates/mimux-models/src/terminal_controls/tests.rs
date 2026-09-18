use super::*;

fn frame(width: f64, height: f64) -> TerminalControlFrame {
    TerminalControlFrame::try_new(width, height).unwrap()
}
fn point(x: f64, y: f64) -> TerminalControlPoint {
    TerminalControlPoint::try_new(x, y).unwrap()
}

#[test]
fn control_opacity_defaults_are_closed_and_target_specific() {
    for behavior in TerminalControlOpacityBehavior::ALL {
        assert_eq!(
            TerminalControlOpacityBehavior::try_from(behavior.id()).unwrap(),
            behavior
        );
    }
    assert!(TerminalControlOpacityBehavior::try_from("invisible").is_err());
    for widget in [
        TerminalControlWidget::KeyboardJoystick,
        TerminalControlWidget::KeyboardDpad,
        TerminalControlWidget::ArrowKeys,
    ] {
        assert_eq!(
            TerminalControlTarget::Widget(widget).default_opacity_behavior(),
            TerminalControlOpacityBehavior::Translucent
        );
    }
    assert_eq!(
        TerminalControlTarget::Widget(TerminalControlWidget::CommandMenu)
            .default_opacity_behavior(),
        TerminalControlOpacityBehavior::Opaque
    );
    for widget in [
        TerminalControlWidget::ScrollRoller,
        TerminalControlWidget::QuickRead,
    ] {
        assert_eq!(
            TerminalControlTarget::Widget(widget).default_opacity_behavior(),
            TerminalControlOpacityBehavior::TranslucentUntilInteraction
        );
    }
    assert_eq!(
        TerminalControlTarget::Action(TerminalActionId::try_new(1).unwrap())
            .default_opacity_behavior(),
        TerminalControlOpacityBehavior::TranslucentUntilInteraction
    );
}

#[test]
fn decoding_rejects_unbounded_geometry_and_duplicate_or_excess_controls() {
    for value in [f64::NAN, f64::INFINITY, -1.0, 16_385.0] {
        assert!(TerminalControlPoint::try_new(value, 0.0).is_err());
        assert!(TerminalControlFrame::try_new(390.0, value).is_err());
    }
    assert!(TerminalControlFrame::try_new(0.0, 800.0).is_err());
    let placement = TerminalControlPlacement::new(
        TerminalControlTarget::Widget(TerminalControlWidget::KeyboardDpad),
        point(0.0, 0.0),
    );
    assert!(matches!(
        TerminalControlVariant::try_new(
            frame(390.0, 520.0),
            frame(390.0, 844.0),
            vec![placement; 2]
        ),
        Err(TerminalControlsError::Duplicate)
    ));
    assert!(matches!(
        TerminalControlVariant::try_new(
            frame(390.0, 520.0),
            frame(390.0, 844.0),
            vec![placement; 13]
        ),
        Err(TerminalControlsError::Limit)
    ));
}

#[test]
fn arrow_keys_decode_and_keep_their_rectangular_footprint_at_the_edges() {
    let arrow_keys =
        TerminalControlTarget::Widget(TerminalControlWidget::try_from("arrow_keys").unwrap());
    assert!((arrow_keys.footprint().width() - 160.0).abs() < f64::EPSILON);
    assert!((arrow_keys.footprint().height() - 40.0).abs() < f64::EPSILON);
    let variant = TerminalControlVariant::try_new(
        frame(390.0, 120.0),
        frame(390.0, 844.0),
        vec![TerminalControlPlacement::new(
            arrow_keys,
            point(222.0, 72.0),
        )],
    )
    .unwrap();

    let projected = variant.project(frame(414.0, 200.0));

    assert_eq!(projected.visible()[0].point(), point(244.0, 152.0));
    assert_eq!(variant.placements()[0].point(), point(222.0, 72.0));
}

#[test]
fn moving_rejects_the_full_dpad_footprint_and_preserves_the_draft() {
    let mut variants = TerminalControlVariants::default();
    let variant = variants.variant_mut(false);
    let dpad = TerminalControlTarget::Widget(TerminalControlWidget::KeyboardDpad);
    variant.add(dpad).unwrap();
    let saved = variant.clone();
    assert!(!variant.move_control(dpad, point(8.0, 208.0), saved.viewport(), saved.screen()));
    assert!(!variant.move_control(dpad, point(304.0, 400.0), saved.viewport(), saved.screen()));
    assert_eq!(*variant, saved);
    assert!(variant.move_control(dpad, point(149.0, 80.0), saved.viewport(), saved.screen()));
    assert_eq!(
        variant
            .placements()
            .iter()
            .find(|placement| placement.target() == dpad)
            .unwrap()
            .point(),
        point(148.0, 80.0)
    );
    assert!(!variants.variant(true).contains(dpad));
}

#[test]
fn projection_reserves_overflow_without_rewriting_saved_positions() {
    let mut variant = TerminalControlVariants::default().variant(false).clone();
    variant.remove(TerminalControlTarget::Widget(
        TerminalControlWidget::CommandMenu,
    ));
    variant
        .add(TerminalControlTarget::Widget(
            TerminalControlWidget::KeyboardDpad,
        ))
        .unwrap();
    for id in 1..=8 {
        variant
            .add(TerminalControlTarget::Action(
                TerminalActionId::try_new(id).unwrap(),
            ))
            .unwrap();
    }
    let saved = variant.clone();
    for (width, height) in [
        (160.0, 128.0),
        (320.0, 180.0),
        (390.0, 520.0),
        (844.0, 600.0),
        (16_384.0, 16_384.0),
    ] {
        let projected = variant.project(frame(width, height));
        assert_eq!(projected.visible().len() + projected.overflow().len(), 12);
        let mut rectangles = projected
            .visible()
            .iter()
            .map(|placement| (placement.point(), placement.target().footprint()))
            .collect::<Vec<_>>();
        if !projected.overflow().is_empty() {
            rectangles.push((
                projected.overflow_point(),
                TerminalControlFootprint::square(48.0),
            ));
        }
        for (index, (point, footprint)) in rectangles.iter().enumerate() {
            assert!(
                point.x() >= 0.0
                    && point.y() >= 0.0
                    && point.x() + footprint.width() <= width
                    && point.y() + footprint.height() <= height
            );
            for (other, other_footprint) in &rectangles[index + 1..] {
                assert!(
                    point.x() + footprint.width() + 8.0 <= other.x()
                        || other.x() + other_footprint.width() + 8.0 <= point.x()
                        || point.y() + footprint.height() + 8.0 <= other.y()
                        || other.y() + other_footprint.height() + 8.0 <= point.y()
                );
            }
        }
    }
    assert!(!variant.project(frame(160.0, 128.0)).overflow().is_empty());
    assert!(variant.project(frame(844.0, 600.0)).overflow().is_empty());
    assert_eq!(variant, saved);
}

#[test]
fn restore_preserves_membership_and_records_both_reference_sizes() {
    let mut variant = TerminalControlVariants::default().variant(true).clone();
    variant.remove(TerminalControlTarget::Widget(
        TerminalControlWidget::ScrollRoller,
    ));
    let action = TerminalControlTarget::Action(TerminalActionId::try_new(77).unwrap());
    variant.add(action).unwrap();
    let targets = variant
        .placements()
        .iter()
        .map(|placement| placement.target())
        .collect::<Vec<_>>();
    variant.restore(frame(640.0, 300.0), frame(640.0, 480.0));
    assert_eq!(
        variant
            .placements()
            .iter()
            .map(|placement| placement.target())
            .collect::<Vec<_>>(),
        targets
    );
    assert_eq!(variant.viewport(), frame(640.0, 300.0));
    assert_eq!(variant.screen(), frame(640.0, 480.0));
    assert_eq!(
        variant
            .placements()
            .iter()
            .find(|placement| placement.target()
                == TerminalControlTarget::Widget(TerminalControlWidget::CommandMenu))
            .unwrap()
            .point(),
        point(584.0, 244.0)
    );
}

#[test]
fn a_bottom_dpad_stays_at_the_bottom_when_the_terminal_grows() {
    let dpad = TerminalControlTarget::Widget(TerminalControlWidget::KeyboardDpad);
    let variant = TerminalControlVariant::try_new(
        frame(414.0, 166.0),
        frame(414.0, 896.0),
        vec![TerminalControlPlacement::new(dpad, point(300.0, 60.0))],
    )
    .unwrap();
    for height in [260.0, 384.0, 768.0] {
        let projection = variant.project(frame(414.0, height));
        let placed = projection.visible()[0];
        assert!((placed.point().x() - 300.0).abs() < 0.001);
        assert!((height - placed.point().y() - dpad.footprint().height() - 8.0).abs() < 0.001);
    }
    assert_eq!(variant.placements()[0].point(), point(300.0, 60.0));
}
