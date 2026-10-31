use leptos::{html, prelude::*};
use leptos_use_element_bounding::{UseElementBoundingReturn, use_element_bounding};

use super::{
    catalog::Control,
    library::ControlLibrary,
    state::{
        Frame, KeyboardMode, Placement, Point, Projection, Setup, Workspace, overflow_position,
    },
};
use crate::shared::ui::{
    button::{Button, ButtonSize, ButtonVariant},
    cardinal_direction::DirectionalInputLabels,
    dialog::{DialogModal, DialogRoot},
    dpad::Dpad,
    icon_button::{IconButton, IconButtonTone},
    joystick::{Joystick, JoystickAxes},
    lucide_icon::LucideIcon,
};

#[derive(Clone, Copy)]
struct Drag {
    control: Control,
    mode: KeyboardMode,
    setup: Setup,
    pointer_id: i32,
    origin: Point,
    start: Point,
    current: Point,
}

#[component]
pub(super) fn ControlCanvas(workspace: Workspace) -> impl IntoView {
    let canvas = NodeRef::<html::Div>::new();
    let simulator = NodeRef::<html::Div>::new();
    let UseElementBoundingReturn {
        height: simulator_height,
        ..
    } = use_element_bounding(simulator);
    let keyboard_height_max = Signal::derive(move || {
        ((simulator_height.get() - 160.0).clamp(0.0, 384.0) / 8.0).floor() * 8.0
    });
    let keyboard_height = Signal::derive(move || {
        f64::from(workspace.keyboard_height.get()).min(keyboard_height_max.get())
    });
    let UseElementBoundingReturn { width, height, .. } = use_element_bounding(canvas);
    Effect::new(move |_| {
        let (width, height) = (width.get(), height.get());
        if width > 0.0 && height > 0.0 {
            workspace.frame.set(Frame::measured(width, height));
        }
    });
    let projection = Memo::new(move |_| workspace.variant().project(workspace.frame.get()));
    let drag = RwSignal::new(None::<Drag>);
    let overflow_open = RwSignal::new(false);
    view! {
        <EditorTools workspace keyboard_height keyboard_height_max />
        <div class="fc-stage">
            <div node_ref=simulator class="fc-simulator">
                <div class="fc-terminal-tab">
                    <LucideIcon icon=icondata::LuTerminal size=15 />
                    <span>"mimux"</span>
                    <span>"~/projects/mimux"</span>
                </div>
                <div
                    node_ref=canvas
                    class="fc-canvas"
                    data-preview=move || workspace.preview.get().to_string()
                    aria-label="Terminal controls canvas"
                >
                    <TerminalBackdrop workspace />
                    <For
                        each=move || {
                            projection
                                .get()
                                .visible
                                .into_iter()
                                .map(|placement| placement.control)
                                .collect::<Vec<_>>()
                        }
                        key=|control| *control
                        children=move |control| {
                            view! { <CanvasControl workspace control projection drag /> }
                        }
                    />
                    <Show when=move || !projection.get().overflow.is_empty()>
                        <button
                            type="button"
                            class="fc-control fc-overflow"
                            aria-label="More controls"
                            style=move || position_style(
                                overflow_position(workspace.frame.get()),
                                48.0,
                            )
                            on:click=move |_| overflow_open.set(true)
                        >
                            <LucideIcon icon=icondata::LuEllipsis size=22 />
                            <span>{move || projection.get().overflow.len()}</span>
                        </button>
                    </Show>
                </div>
                <Show when=move || workspace.mode.get() == KeyboardMode::Shown>
                    <KeyboardPreview height=keyboard_height />
                </Show>
                <div class="fc-canvas-caption">
                    <span>
                        {move || {
                            format!(
                                "{:.0} x {:.0}",
                                workspace.frame.get().width,
                                workspace.frame.get().height,
                            )
                        }}
                    </span>
                    <span>
                        {move || {
                            if workspace.preview.get() {
                                "Interaction preview"
                            } else {
                                "4px grid / 8px spacing"
                            }
                        }}
                    </span>
                </div>
            </div>
            <ControlInspector workspace projection />
        </div>
        <OverflowControls workspace projection overflow_open />
    }
}

#[component]
fn KeyboardPreview(height: Signal<f64>) -> impl IntoView {
    view! {
        <div
            class="fc-keyboard-space"
            data-compact=move || (height.get() < 80.0).to_string()
            style:height=move || format!("{}px", height.get())
        >
            <LucideIcon icon=icondata::LuKeyboard size=26 />
            <strong>"Simulated keyboard"</strong>
            <span>"Controls stay above this area"</span>
        </div>
    }
}

#[component]
fn TerminalBackdrop(workspace: Workspace) -> impl IntoView {
    view! {
        <pre class="fc-terminal-output" aria-hidden="true">
            <span>"developer@mimux ~/projects/mimux"</span>
            {"\n$ git status --short\n M src/terminal.rs\n\n$ "}
            <span class="fc-cursor">" "</span>
        </pre>
        <Show when=move || workspace.variant().controls.is_empty()>
            <div class="fc-empty">
                <LucideIcon icon=icondata::LuMousePointer2 size=26 />
                <strong>"Make room for your workflow"</strong>
                <p>"Add a control, then drag it into place."</p>
            </div>
        </Show>
    }
}

#[component]
fn EditorTools(
    workspace: Workspace,
    keyboard_height: Signal<f64>,
    keyboard_height_max: Signal<f64>,
) -> impl IntoView {
    view! {
        <div class="fc-tools">
            <ControlLibrary workspace />
            <span class="fc-count">
                {move || format!("{} / 12", workspace.variant().controls.len())}
            </span>
            <IconButton
                aria_label="Restore positions"
                disabled=Signal::derive(move || {
                    workspace.variant().controls.is_empty() || workspace.preview.get()
                })
                on_click=Callback::new(move |()| {
                    workspace
                        .edit(|variant| {
                            variant.restore(workspace.frame.get_untracked());
                            variant.screen = screen_frame();
                        });
                    workspace
                        .status
                        .set(
                            "Positions restored for this keyboard state. Save to keep them."
                                .to_owned(),
                        );
                })
            >
                <LucideIcon icon=icondata::LuRotateCcw size=20 />
            </IconButton>
            <Button
                size=ButtonSize::Compact
                variant=ButtonVariant::Secondary
                aria_label="Toggle interaction preview"
                on_click=Callback::new(move |()| {
                    workspace.preview.update(|preview| *preview = !*preview);
                    workspace.selected.set(None);
                    workspace
                        .status
                        .set(
                            if workspace.preview.get_untracked() {
                                "Preview: tap a control to try it."
                            } else {
                                "Edit: drag controls or use arrow keys."
                            }
                                .to_owned(),
                        );
                })
            >
                <LucideIcon icon=icondata::LuPlay size=16 />
                {move || if workspace.preview.get() { "Edit" } else { "Try it" }}
            </Button>
        </div>
        <Show when=move || workspace.mode.get() == KeyboardMode::Shown>
            <label class="fc-keyboard-height">
                <span>"Keyboard height"</span>
                <input
                    type="range"
                    min="0"
                    max=move || keyboard_height_max.get().to_string()
                    step="8"
                    aria-label="Simulated keyboard height"
                    prop:value=move || keyboard_height.get().to_string()
                    on:input=move |event| {
                        if let Ok(height) = event_target_value(&event).parse::<u16>() {
                            workspace.keyboard_height.set(height.min(384));
                        }
                    }
                />
                <output>{move || format!("{:.0}px", keyboard_height.get())}</output>
            </label>
        </Show>
    }
}

#[component]
fn OverflowControls(
    workspace: Workspace,
    projection: Memo<Projection>,
    overflow_open: RwSignal<bool>,
) -> impl IntoView {
    view! {
        <DialogRoot open=overflow_open>
            <DialogModal
                title="More controls"
                description="These controls need more room. Your saved positions are preserved."
                close_label="Close more controls"
            >
                <div class="fc-overflow-items">
                    {move || {
                        projection
                            .get()
                            .overflow
                            .into_iter()
                            .map(move |control| {
                                if workspace.preview.get() {
                                    view! {
                                        <div class="fc-overflow-preview">
                                            <PreviewControl workspace control />
                                            <span>{control.label()}</span>
                                        </div>
                                    }
                                        .into_any()
                                } else {
                                    view! {
                                        <button
                                            type="button"
                                            class="fc-library-item"
                                            on:click=move |_| {
                                                workspace.selected.set(Some(control));
                                                overflow_open.set(false);
                                            }
                                        >
                                            <LucideIcon icon=control.icon() size=22 />
                                            <span>
                                                <strong>{control.label()}</strong>
                                                <small>"Select to inspect or remove"</small>
                                            </span>
                                        </button>
                                    }
                                        .into_any()
                                }
                            })
                            .collect_view()
                    }}
                </div>
            </DialogModal>
        </DialogRoot>
    }
}

fn position_style(point: Point, size: f64) -> String {
    format!(
        "transform:translate({}px,{}px);width:{size}px;height:{size}px",
        point.x, point.y
    )
}

#[component]
fn CanvasControl(
    workspace: Workspace,
    control: Control,
    projection: Memo<Projection>,
    drag: RwSignal<Option<Drag>>,
) -> impl IntoView {
    let button = NodeRef::<html::Button>::new();
    let point = Memo::new(move |_| {
        projection
            .get()
            .visible
            .iter()
            .find(|placement| placement.control == control)
            .map_or(Point::default(), |placement| placement.point)
    });
    let displayed_point = Memo::new(move |_| {
        drag.get()
            .filter(|drag| drag.control == control)
            .map_or(point.get(), |drag| drag.current)
    });
    let invalid = Memo::new(move |_| {
        drag.get().is_some_and(|drag| {
            drag.control == control
                && !workspace.variant().move_control(
                    control,
                    drag.current,
                    workspace.frame.get(),
                    screen_frame(),
                )
        })
    });
    view! {
        <div
            class="fc-control-position"
            style=move || position_style(displayed_point.get(), control.size())
        >
            <Show
                when=move || !workspace.preview.get()
                fallback=move || view! { <PreviewControl workspace control /> }
            >
                <button
                    node_ref=button
                    type="button"
                    class="fc-control fc-edit-control"
                    aria-label=format!("Move {}", control.label())
                    aria-pressed=move || (workspace.selected.get() == Some(control)).to_string()
                    aria-describedby="floating-control-instructions"
                    data-invalid=move || invalid.get().to_string()
                    data-widget=(control.size() > 48.0).then_some("true")
                    title=control.label()
                    on:click=move |_| workspace.selected.set(Some(control))
                    on:pointerdown=move |event| {
                        if event.button() != 0 || drag.get_untracked().is_some() {
                            return;
                        }
                        event.prevent_default();
                        workspace.selected.set(Some(control));
                        if let Some(button) = button.get_untracked() {
                            let _ = button.focus();
                            let _ = button.set_pointer_capture(event.pointer_id());
                        }
                        drag.set(
                            Some(Drag {
                                control,
                                mode: workspace.mode.get_untracked(),
                                setup: workspace.setup.get_untracked(),
                                pointer_id: event.pointer_id(),
                                origin: point.get_untracked(),
                                start: Point {
                                    x: f64::from(event.client_x()),
                                    y: f64::from(event.client_y()),
                                },
                                current: point.get_untracked(),
                            }),
                        );
                    }
                    on:pointermove=move |event| {
                        drag.update(|drag| {
                            if let Some(drag) = drag && drag.control == control
                                && drag.pointer_id == event.pointer_id()
                            {
                                drag.current = Point {
                                    x: drag.origin.x + f64::from(event.client_x()) - drag.start.x,
                                    y: drag.origin.y + f64::from(event.client_y()) - drag.start.y,
                                }
                                    .snapped();
                            }
                        });
                    }
                    on:pointerup=move |event| {
                        if let Some(current) = drag.get_untracked() && current.control == control
                            && current.pointer_id == event.pointer_id()
                        {
                            if current.mode == workspace.mode.get_untracked()
                                && current.setup == workspace.setup.get_untracked()
                                && current.current != current.origin
                            {
                                move_control(workspace, control, current.current);
                            }
                            drag.set(None);
                            if let Some(button) = button.get_untracked() {
                                let _ = button.release_pointer_capture(event.pointer_id());
                            }
                        }
                    }
                    on:pointercancel=move |_| drag.set(None)
                    on:lostpointercapture=move |_| drag.set(None)
                    on:keydown=move |event| {
                        if event.key() == "Escape" && drag.get_untracked().is_some() {
                            event.prevent_default();
                            event.stop_propagation();
                            drag.set(None);
                            return;
                        }
                        let step = if event.shift_key() { 16.0 } else { 4.0 };
                        let offset = match event.key().as_str() {
                            "ArrowLeft" => Point { x: -step, y: 0.0 },
                            "ArrowRight" => Point { x: step, y: 0.0 },
                            "ArrowUp" => Point { x: 0.0, y: -step },
                            "ArrowDown" => Point { x: 0.0, y: step },
                            _ => return,
                        };
                        event.prevent_default();
                        let point = point.get_untracked();
                        move_control(
                            workspace,
                            control,
                            Point {
                                x: point.x + offset.x,
                                y: point.y + offset.y,
                            },
                        );
                    }
                >
                    <LucideIcon icon=control.icon() size=22 />
                    <span class="fc-control-label">{control.label()}</span>
                </button>
            </Show>
        </div>
    }
}

fn screen_frame() -> Frame {
    let window = window();
    Frame::measured(
        window
            .inner_width()
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or(390.0),
        window
            .inner_height()
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or(844.0),
    )
}

fn move_control(workspace: Workspace, control: Control, point: Point) {
    let mut moved = false;
    workspace.edit(|variant| {
        moved = variant.move_control(
            control,
            point,
            workspace.frame.get_untracked(),
            screen_frame(),
        );
    });
    workspace.status.set(if moved {
        format!(
            "{} positioned. Save to keep both variants.",
            control.label()
        )
    } else {
        "Keep 8px between controls and stay inside the terminal. Position unchanged.".to_owned()
    });
}

#[component]
fn PreviewControl(workspace: Workspace, control: Control) -> impl IntoView {
    if control == Control::Dpad {
        view! {
            <Dpad
                labels=DirectionalInputLabels::new(
                    control.label(),
                    "Move up",
                    "Move right",
                    "Move down",
                    "Move left",
                )
                repeat_delay_ms=150
                repeat_interval_ms=50
                on_direction_start=Callback::new(|()| true)
                on_direction=Callback::new(move |direction| {
                    workspace.status.set(format!("{}: {direction:?}", control.label()));
                })
                on_direction_end=Callback::new(|()| {})
            />
        }
        .into_any()
    } else if matches!(control, Control::Keyboard | Control::Scroll) {
        view! {
            <Joystick
                axes=if control == Control::Scroll {
                    JoystickAxes::Vertical
                } else {
                    JoystickAxes::HorizontalAndVertical
                }
                aria_label=control.label().to_owned()
                initial_tick_on_engage=true
                on_drive_start=Callback::new(|()| true)
                on_drive=Callback::new(move |direction| {
                    workspace.status.set(format!("{}: {direction:?}", control.label()));
                })
                on_drive_end=Callback::new(|()| {})
            >
                <LucideIcon icon=control.icon() size=22 />
            </Joystick>
        }
        .into_any()
    } else {
        view! {
            <button
                type="button"
                class="fc-control"
                aria-label=control.label()
                title=control.detail()
                on:click=move |_| workspace.status.set(control.activation_message())
            >
                <LucideIcon icon=control.icon() size=22 />
            </button>
        }
        .into_any()
    }
}

#[component]
fn ControlInspector(workspace: Workspace, projection: Memo<Projection>) -> impl IntoView {
    view! {
        <aside class="fc-inspector" aria-label="Selected control">
            <div id="floating-control-instructions" class="fc-instructions">
                {move || {
                    if workspace.preview.get() {
                        "Try the controls. Switch back to Edit to move them."
                    } else {
                        "Drag a control, or select it and use the arrow keys. Shift moves four grid steps."
                    }
                }}
            </div>
            {move || {
                workspace
                    .selected
                    .get()
                    .map(|control| {
                        let position = projection
                            .get()
                            .visible
                            .iter()
                            .find(|placement| placement.control == control)
                            .copied();
                        view! {
                            <div class="fc-selected-heading">
                                <LucideIcon icon=control.icon() size=20 />
                                <strong>{control.label()}</strong>
                                <IconButton
                                    aria_label="Remove selected control"
                                    tone=IconButtonTone::Danger
                                    on_click=Callback::new(move |()| {
                                        workspace.edit(|variant| variant.remove(control));
                                        workspace.selected.set(None);
                                        workspace
                                            .status
                                            .set(
                                                format!(
                                                    "{} removed from this keyboard state.",
                                                    control.label(),
                                                ),
                                            );
                                    })
                                >
                                    <LucideIcon icon=icondata::LuTrash2 size=18 />
                                </IconButton>
                            </div>
                            <p class="fc-hint">{control.detail()}</p>
                            <p class="fc-position">
                                {position
                                    .map_or_else(
                                        || "In overflow until more room is available".to_owned(),
                                        |placement| {
                                            format!(
                                                "X {:.0} / Y {:.0}",
                                                placement.point.x,
                                                placement.point.y,
                                            )
                                        },
                                    )}
                            </p>
                            {position
                                .map(|Placement { point, .. }| {
                                    view! {
                                        <div
                                            class="fc-nudge"
                                            role="group"
                                            aria-label="Move selected control"
                                        >
                                            {[
                                                ("Move left", icondata::LuArrowLeft, -4.0, 0.0),
                                                ("Move up", icondata::LuArrowUp, 0.0, -4.0),
                                                ("Move down", icondata::LuArrowDown, 0.0, 4.0),
                                                ("Move right", icondata::LuArrowRight, 4.0, 0.0),
                                            ]
                                                .into_iter()
                                                .map(move |(label, icon, x, y)| {
                                                    view! {
                                                        <IconButton
                                                            aria_label=label
                                                            on_click=Callback::new(move |()| move_control(
                                                                workspace,
                                                                control,
                                                                Point {
                                                                    x: point.x + x,
                                                                    y: point.y + y,
                                                                },
                                                            ))
                                                        >
                                                            <LucideIcon icon size=18 />
                                                        </IconButton>
                                                    }
                                                })
                                                .collect_view()}
                                        </div>
                                    }
                                })}
                        }
                    })
            }}
            <Show when=move || !projection.get().overflow.is_empty()>
                <p class="fc-overflow-notice">
                    <LucideIcon icon=icondata::LuEllipsis size=18 />
                    {move || {
                        format!(
                            "{} in More controls. Saved positions are unchanged.",
                            projection.get().overflow.len(),
                        )
                    }}
                </p>
            </Show>
        </aside>
    }
}
