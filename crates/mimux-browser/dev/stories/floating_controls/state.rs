use leptos::prelude::*;
use mimux_models::TerminalBuiltInAction;

use super::catalog::Control;

pub(super) const CONTROL_LIMIT: usize = 12;
pub(super) const CONTROL_GAP: f64 = 8.0;
pub(super) const GRID_STEP: f64 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeyboardMode {
    Hidden,
    Shown,
}

impl KeyboardMode {
    pub(super) const ALL: [Self; 2] = [Self::Hidden, Self::Shown];

    pub(super) const fn index(self) -> usize {
        match self {
            Self::Hidden => 0,
            Self::Shown => 1,
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Hidden => "Keyboard hidden",
            Self::Shown => "Keyboard shown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Frame {
    pub(super) width: f64,
    pub(super) height: f64,
}

impl Frame {
    pub(super) fn measured(width: f64, height: f64) -> Self {
        Self {
            width: width.clamp(1.0, 2048.0),
            height: height.clamp(1.0, 1600.0),
        }
    }

    pub(super) fn contains(self, point: Point, size: f64) -> bool {
        point.x >= CONTROL_GAP
            && point.y >= CONTROL_GAP
            && point.x + size + CONTROL_GAP <= self.width
            && point.y + size + CONTROL_GAP <= self.height
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Point {
    pub(super) x: f64,
    pub(super) y: f64,
}

impl Point {
    pub(super) fn snapped(self) -> Self {
        Self {
            x: (self.x / GRID_STEP).round() * GRID_STEP,
            y: (self.y / GRID_STEP).round() * GRID_STEP,
        }
    }

    fn distance_squared(self, other: Self) -> f64 {
        (self.x - other.x).powi(2) + (self.y - other.y).powi(2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Placement {
    pub(super) control: Control,
    pub(super) point: Point,
}

impl Placement {
    fn separated(self, other: Self) -> bool {
        self.point.x + self.control.size() + CONTROL_GAP <= other.point.x
            || other.point.x + other.control.size() + CONTROL_GAP <= self.point.x
            || self.point.y + self.control.size() + CONTROL_GAP <= other.point.y
            || other.point.y + other.control.size() + CONTROL_GAP <= self.point.y
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Variant {
    pub(super) controls: Vec<Placement>,
    pub(super) reference: Frame,
    pub(super) screen: Frame,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Projection {
    pub(super) visible: Vec<Placement>,
    pub(super) overflow: Vec<Control>,
}

impl Variant {
    fn new(mode: KeyboardMode, controls: &[Control]) -> Self {
        let reference = Frame {
            width: 390.0,
            height: if mode == KeyboardMode::Hidden {
                520.0
            } else {
                256.0
            },
        };
        let mut variant = Self {
            controls: controls
                .iter()
                .map(|control| Placement {
                    control: *control,
                    point: Point::default(),
                })
                .collect(),
            reference,
            screen: Frame {
                width: 390.0,
                height: 844.0,
            },
        };
        variant.restore(reference);
        variant
    }

    pub(super) fn project(&self, frame: Frame) -> Projection {
        let projection = self.project_with_reservation(frame, false);
        if projection.overflow.is_empty() {
            projection
        } else {
            self.project_with_reservation(frame, true)
        }
    }

    fn project_with_reservation(&self, frame: Frame, reserve_overflow: bool) -> Projection {
        let mut occupied = Vec::with_capacity(CONTROL_LIMIT + 1);
        if reserve_overflow {
            occupied.push(Placement {
                control: Control::Overflow,
                point: overflow_position(frame),
            });
        }
        let mut projection = Projection::default();
        for placement in &self.controls {
            let desired = Point {
                x: placement.point.x * frame.width / self.reference.width,
                y: placement.point.y * frame.height / self.reference.height,
            };
            if let Some(point) = nearest_free(placement.control, desired, frame, &occupied) {
                let placed = Placement {
                    control: placement.control,
                    point,
                };
                occupied.push(placed);
                projection.visible.push(placed);
            } else {
                projection.overflow.push(placement.control);
            }
        }
        projection
    }

    fn fill_with_built_ins(&mut self) {
        for action in TerminalBuiltInAction::ALL {
            self.add(Control::BuiltIn(action));
        }
    }

    pub(super) fn contains(&self, control: Control) -> bool {
        self.controls
            .iter()
            .any(|placement| placement.control == control)
    }

    pub(super) fn add(&mut self, control: Control) -> bool {
        if self.controls.len() >= CONTROL_LIMIT || self.contains(control) {
            return false;
        }
        let desired = default_position(control, self.controls.len(), self.reference);
        let point =
            nearest_free(control, desired, self.reference, &self.controls).unwrap_or(desired);
        self.controls.push(Placement { control, point });
        true
    }

    pub(super) fn remove(&mut self, control: Control) {
        self.controls
            .retain(|placement| placement.control != control);
    }

    pub(super) fn move_control(
        &mut self,
        control: Control,
        point: Point,
        frame: Frame,
        screen: Frame,
    ) -> bool {
        let point = point.snapped();
        let projection = self.project(frame);
        let candidate = Placement { control, point };
        if !frame.contains(point, control.size())
            || projection
                .visible
                .iter()
                .any(|other| other.control != control && !candidate.separated(*other))
            || (!projection.overflow.is_empty()
                && !candidate.separated(Placement {
                    control: Control::Overflow,
                    point: overflow_position(frame),
                }))
        {
            return false;
        }
        for placement in &mut self.controls {
            placement.point = projection
                .visible
                .iter()
                .find(|visible| visible.control == placement.control)
                .map_or(
                    Point {
                        x: placement.point.x * frame.width / self.reference.width,
                        y: placement.point.y * frame.height / self.reference.height,
                    },
                    |visible| visible.point,
                );
        }
        self.reference = frame;
        self.screen = screen;
        if let Some(placement) = self
            .controls
            .iter_mut()
            .find(|placement| placement.control == control)
        {
            placement.point = point;
            true
        } else {
            false
        }
    }

    pub(super) fn restore(&mut self, frame: Frame) {
        self.reference = frame;
        let mut occupied = Vec::with_capacity(CONTROL_LIMIT);
        for (index, placement) in self.controls.iter_mut().enumerate() {
            let desired = default_position(placement.control, index, frame);
            placement.point =
                nearest_free(placement.control, desired, frame, &occupied).unwrap_or(desired);
            occupied.push(*placement);
        }
    }
}

pub(super) fn overflow_position(frame: Frame) -> Point {
    Point {
        x: (frame.width - 48.0 - CONTROL_GAP).max(0.0),
        y: (frame.height - 48.0 - CONTROL_GAP).max(0.0),
    }
}

fn default_position(control: Control, index: usize, frame: Frame) -> Point {
    let right = frame.width - control.size() - CONTROL_GAP;
    let bottom = frame.height - control.size() - CONTROL_GAP;
    match control {
        Control::Keyboard | Control::Dpad => Point {
            x: CONTROL_GAP,
            y: frame.height * 0.4,
        },
        Control::Scroll => Point {
            x: right,
            y: frame.height * 0.4,
        },
        Control::Menu => Point {
            x: right,
            y: bottom,
        },
        Control::QuickRead => Point {
            x: right,
            y: CONTROL_GAP,
        },
        _ => Point {
            x: if index.is_multiple_of(2) {
                right
            } else {
                CONTROL_GAP
            },
            y: bottom,
        },
    }
}

fn nearest_free(
    control: Control,
    desired: Point,
    frame: Frame,
    occupied: &[Placement],
) -> Option<Point> {
    let desired = Point {
        x: desired.x.clamp(
            CONTROL_GAP,
            (frame.width - control.size() - CONTROL_GAP).max(CONTROL_GAP),
        ),
        y: desired.y.clamp(
            CONTROL_GAP,
            (frame.height - control.size() - CONTROL_GAP).max(CONTROL_GAP),
        ),
    }
    .snapped();
    let fits = |point| {
        frame.contains(point, control.size())
            && occupied
                .iter()
                .all(|other| (Placement { control, point }).separated(*other))
    };
    if fits(desired) {
        return Some(desired);
    }
    let mut best = None;
    let mut distance = f64::INFINITY;
    let mut y = CONTROL_GAP;
    while y + control.size() + CONTROL_GAP <= frame.height {
        let mut x = CONTROL_GAP;
        while x + control.size() + CONTROL_GAP <= frame.width {
            let point = Point { x, y };
            let candidate_distance = point.distance_squared(desired);
            if candidate_distance < distance && fits(point) {
                best = Some(point);
                distance = candidate_distance;
            }
            x += CONTROL_GAP;
        }
        y += CONTROL_GAP;
    }
    best
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Setup {
    Everyday,
    Minimal,
}

impl Setup {
    pub(super) const ALL: [Self; 2] = [Self::Everyday, Self::Minimal];

    pub(super) const fn index(self) -> usize {
        match self {
            Self::Everyday => 0,
            Self::Minimal => 1,
        }
    }

    pub(super) const fn title(self) -> &'static str {
        match self {
            Self::Everyday => "Everyday",
            Self::Minimal => "Minimal",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Arrangement {
    pub(super) variants: [Variant; 2],
}

impl Arrangement {
    fn initial(setup: Setup) -> Self {
        let hidden = if setup == Setup::Everyday {
            vec![
                Control::Keyboard,
                Control::Scroll,
                Control::Menu,
                Control::AltW,
                Control::Hello,
            ]
        } else {
            vec![Control::Menu, Control::AltW]
        };
        let shown = if setup == Setup::Everyday {
            vec![
                Control::Menu,
                Control::AltW,
                Control::BuiltIn(TerminalBuiltInAction::Escape),
            ]
        } else {
            vec![Control::AltW]
        };
        Self {
            variants: [
                Variant::new(KeyboardMode::Hidden, &hidden),
                Variant::new(KeyboardMode::Shown, &shown),
            ],
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Workspace {
    pub(super) setup: RwSignal<Setup>,
    pub(super) mode: RwSignal<KeyboardMode>,
    pub(super) selected: RwSignal<Option<Control>>,
    pub(super) status: RwSignal<String>,
    pub(super) pending: RwSignal<bool>,
    pub(super) save_error: RwSignal<bool>,
    pub(super) preview: RwSignal<bool>,
    pub(super) keyboard_height: RwSignal<u16>,
    pub(super) frame: RwSignal<Frame>,
    drafts: [RwSignal<Arrangement>; 2],
    saved: [RwSignal<Arrangement>; 2],
}

impl Workspace {
    pub(super) fn new(empty: bool, crowded: bool) -> Self {
        let mut everyday = Arrangement::initial(Setup::Everyday);
        if empty {
            for variant in &mut everyday.variants {
                variant.controls.clear();
            }
        } else if crowded {
            for variant in &mut everyday.variants {
                variant.fill_with_built_ins();
            }
        }
        let minimal = Arrangement::initial(Setup::Minimal);
        Self {
            setup: RwSignal::new(Setup::Everyday),
            mode: RwSignal::new(if crowded {
                KeyboardMode::Shown
            } else {
                KeyboardMode::Hidden
            }),
            selected: RwSignal::new(None),
            status: RwSignal::new(String::new()),
            pending: RwSignal::new(false),
            save_error: RwSignal::new(false),
            preview: RwSignal::new(false),
            keyboard_height: RwSignal::new(if crowded { 384 } else { 256 }),
            frame: RwSignal::new(Frame {
                width: 390.0,
                height: 520.0,
            }),
            drafts: [
                RwSignal::new(everyday.clone()),
                RwSignal::new(minimal.clone()),
            ],
            saved: [RwSignal::new(everyday), RwSignal::new(minimal)],
        }
    }

    pub(super) fn draft(self) -> RwSignal<Arrangement> {
        self.drafts[self.setup.get().index()]
    }

    pub(super) fn variant(self) -> Variant {
        self.draft().get().variants[self.mode.get().index()].clone()
    }

    pub(super) fn edit(self, change: impl FnOnce(&mut Variant)) {
        let mode = self.mode.get_untracked();
        self.drafts[self.setup.get_untracked().index()]
            .update(|draft| change(&mut draft.variants[mode.index()]));
        self.save_error.set(false);
    }

    pub(super) fn dirty(self) -> bool {
        let index = self.setup.get().index();
        self.drafts[index].get() != self.saved[index].get()
    }

    pub(super) fn save(self) {
        let index = self.setup.get_untracked().index();
        self.saved[index].set(self.drafts[index].get_untracked());
        self.save_error.set(false);
        self.status.set("Both keyboard variants saved.".to_owned());
    }

    pub(super) fn discard(self) {
        let index = self.setup.get_untracked().index();
        self.drafts[index].set(self.saved[index].get_untracked());
        self.selected.set(None);
        self.save_error.set(false);
        self.status.set("Unsaved changes discarded.".to_owned());
    }
}
