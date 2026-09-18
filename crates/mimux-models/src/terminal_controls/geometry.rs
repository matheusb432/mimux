use super::{
    TERMINAL_CONTROL_GAP, TERMINAL_CONTROL_GRID, TERMINAL_CONTROLS_MAX, TerminalControlFootprint,
    TerminalControlFrame, TerminalControlPlacement, TerminalControlPoint,
    TerminalControlProjection, TerminalControlTarget, TerminalControlVariant,
    TerminalControlWidget, TerminalControlsError,
};

#[derive(Clone, Copy)]
struct Occupied {
    point: TerminalControlPoint,
    footprint: TerminalControlFootprint,
}
impl Occupied {
    fn separated(self, other: Self) -> bool {
        self.point.x + self.footprint.width + TERMINAL_CONTROL_GAP <= other.point.x
            || other.point.x + other.footprint.width + TERMINAL_CONTROL_GAP <= self.point.x
            || self.point.y + self.footprint.height + TERMINAL_CONTROL_GAP <= other.point.y
            || other.point.y + other.footprint.height + TERMINAL_CONTROL_GAP <= self.point.y
    }
}
impl From<TerminalControlPlacement> for Occupied {
    fn from(placement: TerminalControlPlacement) -> Self {
        Self {
            point: placement.point,
            footprint: placement.target.footprint(),
        }
    }
}
impl TerminalControlPoint {
    fn snapped(self) -> Self {
        Self {
            x: (self.x / TERMINAL_CONTROL_GRID).round() * TERMINAL_CONTROL_GRID,
            y: (self.y / TERMINAL_CONTROL_GRID).round() * TERMINAL_CONTROL_GRID,
        }
    }
    fn project(
        self,
        reference: TerminalControlFrame,
        frame: TerminalControlFrame,
        footprint: TerminalControlFootprint,
    ) -> Self {
        Self {
            x: project_axis(self.x, reference.width, frame.width, footprint.width),
            y: project_axis(self.y, reference.height, frame.height, footprint.height),
        }
    }
    fn distance_squared(self, other: Self) -> f64 {
        (self.x - other.x).powi(2) + (self.y - other.y).powi(2)
    }
}
fn project_axis(position: f64, reference: f64, current: f64, size: f64) -> f64 {
    let travel = |dimension: f64| {
        (((dimension - size - TERMINAL_CONTROL_GAP) / TERMINAL_CONTROL_GRID).floor()
            * TERMINAL_CONTROL_GRID
            - TERMINAL_CONTROL_GAP)
            .max(0.0)
    };
    let reference_travel = travel(reference);
    let fraction = if reference_travel > 0.0 {
        ((position - TERMINAL_CONTROL_GAP) / reference_travel).clamp(0.0, 1.0)
    } else {
        0.5
    };
    TERMINAL_CONTROL_GAP + fraction * travel(current)
}
impl TerminalControlFrame {
    fn contains(self, point: TerminalControlPoint, footprint: TerminalControlFootprint) -> bool {
        point.x >= TERMINAL_CONTROL_GAP
            && point.y >= TERMINAL_CONTROL_GAP
            && point.x + footprint.width + TERMINAL_CONTROL_GAP <= self.width
            && point.y + footprint.height + TERMINAL_CONTROL_GAP <= self.height
    }
}
impl TerminalControlVariant {
    #[must_use]
    pub fn project(&self, frame: TerminalControlFrame) -> TerminalControlProjection {
        let projection = self.project_reserved(frame, false);
        if projection.overflow.is_empty() {
            projection
        } else {
            self.project_reserved(frame, true)
        }
    }
    fn project_reserved(
        &self,
        frame: TerminalControlFrame,
        reserve: bool,
    ) -> TerminalControlProjection {
        let overflow_point = TerminalControlPoint {
            x: (frame.width - 48.0 - TERMINAL_CONTROL_GAP).max(0.0),
            y: (frame.height - 48.0 - TERMINAL_CONTROL_GAP).max(0.0),
        };
        let mut occupied = Vec::with_capacity(TERMINAL_CONTROLS_MAX + 1);
        if reserve {
            occupied.push(Occupied {
                point: overflow_point,
                footprint: TerminalControlFootprint::square(48.0),
            });
        }
        let mut projection = TerminalControlProjection {
            visible: Vec::new(),
            overflow: Vec::new(),
            overflow_point,
        };
        for placement in &self.placements {
            let footprint = placement.target.footprint();
            let desired = placement.point.project(self.viewport, frame, footprint);
            if let Some(point) = nearest_free(footprint, desired, frame, &occupied) {
                let placement = TerminalControlPlacement::new(placement.target, point);
                occupied.push(placement.into());
                projection.visible.push(placement);
            } else {
                projection.overflow.push(placement.target);
            }
        }
        projection
    }
    pub fn add(&mut self, target: TerminalControlTarget) -> Result<(), TerminalControlsError> {
        if self.placements.len() >= TERMINAL_CONTROLS_MAX {
            return Err(TerminalControlsError::Limit);
        }
        if self.contains(target) {
            return Err(TerminalControlsError::Duplicate);
        }
        let desired = default_position(target, self.placements.len(), self.viewport);
        let occupied = self
            .placements
            .iter()
            .copied()
            .map(Occupied::from)
            .collect::<Vec<_>>();
        let point =
            nearest_free(target.footprint(), desired, self.viewport, &occupied).unwrap_or(desired);
        self.placements
            .push(TerminalControlPlacement::new(target, point));
        Ok(())
    }
    /// A rejected move leaves both coordinates and reference dimensions unchanged.
    pub fn move_control(
        &mut self,
        target: TerminalControlTarget,
        point: TerminalControlPoint,
        frame: TerminalControlFrame,
        screen: TerminalControlFrame,
    ) -> bool {
        if !self.contains(target) {
            return false;
        }
        let point = point.snapped();
        let candidate = Occupied {
            point,
            footprint: target.footprint(),
        };
        let projection = self.project(frame);
        if !frame.contains(point, target.footprint())
            || projection
                .visible
                .iter()
                .any(|other| other.target != target && !candidate.separated((*other).into()))
            || (!projection.overflow.is_empty()
                && !candidate.separated(Occupied {
                    point: projection.overflow_point,
                    footprint: TerminalControlFootprint::square(48.0),
                }))
        {
            return false;
        }
        self.rebase(frame, screen);
        if let Some(placement) = self
            .placements
            .iter_mut()
            .find(|placement| placement.target == target)
        {
            placement.point = point;
        }
        true
    }
    /// Records the visible arrangement when editing at a new reference size.
    /// Runtime resizing must use `project` instead to preserve configured positions.
    pub fn rebase(&mut self, frame: TerminalControlFrame, screen: TerminalControlFrame) {
        let projection = self.project(frame);
        for placement in &mut self.placements {
            placement.point = projection
                .visible
                .iter()
                .find(|visible| visible.target == placement.target)
                .map_or_else(
                    || {
                        placement
                            .point
                            .project(self.viewport, frame, placement.target.footprint())
                    },
                    |visible| visible.point,
                );
        }
        self.viewport = frame;
        self.screen = screen;
    }
    pub fn restore(&mut self, frame: TerminalControlFrame, screen: TerminalControlFrame) {
        let mut occupied = Vec::with_capacity(TERMINAL_CONTROLS_MAX);
        for (index, placement) in self.placements.iter_mut().enumerate() {
            let desired = default_position(placement.target, index, frame);
            placement.point = nearest_free(placement.target.footprint(), desired, frame, &occupied)
                .unwrap_or(desired);
            occupied.push((*placement).into());
        }
        self.viewport = frame;
        self.screen = screen;
    }
}
fn default_position(
    target: TerminalControlTarget,
    index: usize,
    frame: TerminalControlFrame,
) -> TerminalControlPoint {
    let footprint = target.footprint();
    let right = (frame.width - footprint.width - TERMINAL_CONTROL_GAP).max(TERMINAL_CONTROL_GAP);
    let bottom = (frame.height - footprint.height - TERMINAL_CONTROL_GAP).max(TERMINAL_CONTROL_GAP);
    match target {
        TerminalControlTarget::Widget(
            TerminalControlWidget::KeyboardJoystick
            | TerminalControlWidget::KeyboardDpad
            | TerminalControlWidget::ArrowKeys,
        ) => TerminalControlPoint {
            x: TERMINAL_CONTROL_GAP,
            y: frame.height * 0.4,
        },
        TerminalControlTarget::Widget(TerminalControlWidget::ScrollRoller) => {
            TerminalControlPoint {
                x: right,
                y: frame.height * 0.4,
            }
        }
        TerminalControlTarget::Widget(TerminalControlWidget::QuickRead) => TerminalControlPoint {
            x: right,
            y: TERMINAL_CONTROL_GAP,
        },
        TerminalControlTarget::Widget(TerminalControlWidget::CommandMenu) => TerminalControlPoint {
            x: right,
            y: bottom,
        },
        _ => TerminalControlPoint {
            x: if index.is_multiple_of(2) {
                right
            } else {
                TERMINAL_CONTROL_GAP
            },
            y: bottom,
        },
    }
    .snapped()
}

fn nearest_free(
    footprint: TerminalControlFootprint,
    desired: TerminalControlPoint,
    frame: TerminalControlFrame,
    occupied: &[Occupied],
) -> Option<TerminalControlPoint> {
    let limit_x = ((frame.width - footprint.width - TERMINAL_CONTROL_GAP) / TERMINAL_CONTROL_GRID)
        .floor()
        * TERMINAL_CONTROL_GRID;
    let limit_y =
        ((frame.height - footprint.height - TERMINAL_CONTROL_GAP) / TERMINAL_CONTROL_GRID).floor()
            * TERMINAL_CONTROL_GRID;
    if limit_x < TERMINAL_CONTROL_GAP || limit_y < TERMINAL_CONTROL_GAP {
        return None;
    }
    let desired = TerminalControlPoint {
        x: desired.x.clamp(TERMINAL_CONTROL_GAP, limit_x),
        y: desired.y.clamp(TERMINAL_CONTROL_GAP, limit_y),
    }
    .snapped();
    let mut xs = vec![desired.x, TERMINAL_CONTROL_GAP, limit_x];
    let mut ys = vec![desired.y, TERMINAL_CONTROL_GAP, limit_y];
    // The nearest free grid point lies at the desired coordinate, a viewport edge,
    // or an obstacle edge. Candidate count depends on controls, not screen resolution.
    for other in occupied {
        xs.extend([
            ((other.point.x - footprint.width - TERMINAL_CONTROL_GAP) / TERMINAL_CONTROL_GRID)
                .floor()
                * TERMINAL_CONTROL_GRID,
            ((other.point.x + other.footprint.width + TERMINAL_CONTROL_GAP)
                / TERMINAL_CONTROL_GRID)
                .ceil()
                * TERMINAL_CONTROL_GRID,
        ]);
        ys.extend([
            ((other.point.y - footprint.height - TERMINAL_CONTROL_GAP) / TERMINAL_CONTROL_GRID)
                .floor()
                * TERMINAL_CONTROL_GRID,
            ((other.point.y + other.footprint.height + TERMINAL_CONTROL_GAP)
                / TERMINAL_CONTROL_GRID)
                .ceil()
                * TERMINAL_CONTROL_GRID,
        ]);
    }
    xs.into_iter()
        .flat_map(|x| ys.iter().map(move |y| TerminalControlPoint { x, y: *y }))
        .filter(|point| {
            frame.contains(*point, footprint)
                && occupied.iter().all(|other| {
                    (Occupied {
                        point: *point,
                        footprint,
                    })
                    .separated(*other)
                })
        })
        .min_by(|left, right| {
            left.distance_squared(desired)
                .total_cmp(&right.distance_squared(desired))
        })
}
