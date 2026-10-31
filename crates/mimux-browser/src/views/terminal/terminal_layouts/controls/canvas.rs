mod calibration;
mod inspector;
mod preview;

use leptos::{html, prelude::*};
use leptos_i18n::{t_string, td_string};
use leptos_use_element_size::{UseElementSizeReturn, use_element_size};
use mimux_i18n::use_i18n;
use mimux_models::terminal_controls::{
    TerminalControlFrame, TerminalControlPoint, TerminalControlProjection, TerminalControlTarget,
    TerminalControlWidget,
};

use super::{
    library::ControlLibrary,
    state::{Workspace, screen_frame},
};
use crate::shared::ui::{
    arrow_keys::{ArrowKeys, ArrowKeysPreview},
    button::{Button, ButtonSize, ButtonVariant},
    cardinal_direction::{CardinalDirection, DirectionalInputLabels},
    icon_button::IconButton,
    lucide_icon::LucideIcon,
};

/// Arrow-key nudge for a selected control, in reference-frame pixels.
const CONTROL_NUDGE_STEP_PX: f64 = 4.0;
/// Shift+arrow nudge for a selected control, in reference-frame pixels.
const CONTROL_NUDGE_STEP_COARSE_PX: f64 = 16.0;
const CANVAS_PAN_STEP_PX: f64 = 80.0;

#[derive(Clone, Copy)]
struct Drag {
    target: TerminalControlTarget,
    shown: bool,
    pointer_id: i32,
    origin: TerminalControlPoint,
    start_x: f64,
    start_y: f64,
    x: f64,
    y: f64,
}

#[component]
pub(super) fn ControlCanvas(workspace: Workspace) -> impl IntoView {
    let probe = NodeRef::<html::Div>::new();
    let scroll = NodeRef::<html::Div>::new();
    let UseElementSizeReturn { width, height } = use_element_size(probe);
    let area = use_element_size(scroll);
    Effect::new(move |_| {
        if let Ok(frame) = TerminalControlFrame::try_new(width.get(), height.get())
            && frame != workspace.viewport.get_untracked().hidden
        {
            workspace
                .viewport
                .update(|viewport| viewport.hidden = frame);
        }
    });
    let keyboard_height = Signal::derive(move || {
        workspace
            .viewport
            .get()
            .keyboard_height
            .min(workspace.viewport.get().hidden.height() - 1.0)
    });
    Effect::new(move |_| {
        let frame = super::viewport::terminal_frame(
            workspace.viewport.get().hidden,
            if workspace.shown.get() {
                keyboard_height.get()
            } else {
                0.0
            },
        );
        if frame != workspace.frame.get_untracked() {
            workspace.frame.set(frame);
        }
    });
    let scale = Signal::derive(move || {
        if workspace.viewport.get().fit {
            super::viewport::fit_scale(workspace.frame.get(), area.width.get(), area.height.get())
        } else {
            1.0
        }
    });
    let projection = Memo::new(move |_| workspace.variant().project(workspace.frame.get()));
    let overflow_open = RwSignal::new(false);
    view! {
        <div node_ref=probe class="controls-viewport-probe" aria-hidden="true" />
        <EditorTools workspace />
        <inspector::PlacedControls workspace />
        <div class="controls-stage">
            <div class="controls-simulator">
                <CanvasViewport workspace projection overflow_open scale scroll />
                <Show when=move || workspace.shown.get()>
                    <KeyboardSettings workspace keyboard_height />
                </Show>
                <Show when=move || !workspace.viewport.get().fit>
                    <CanvasPanControls scroll />
                </Show>
                <CanvasCaption workspace scale />
            </div>
            <inspector::ControlInspector workspace projection />
        </div>
        <inspector::OverflowControls workspace projection overflow_open />
    }
}

#[component]
fn CanvasViewport(
    workspace: Workspace,
    projection: Memo<TerminalControlProjection>,
    overflow_open: RwSignal<bool>,
    scale: Signal<f64>,
    scroll: NodeRef<html::Div>,
) -> impl IntoView {
    let i18n = use_i18n();
    Effect::new(move |_| {
        let selected = workspace.selected.get();
        let fit = workspace.viewport.get().fit;
        if let Some(scroll) = scroll.get_untracked() {
            if fit {
                scroll.scroll_to_with_x_and_y(0.0, 0.0);
            } else if let Some(target) = selected
                && let Some(placement) = projection
                    .get_untracked()
                    .visible()
                    .iter()
                    .find(|placement| placement.target() == target)
            {
                scroll.scroll_to_with_x_and_y(
                    placement.point().x() - f64::from(scroll.client_width()) / 2.0
                        + target.footprint().width() / 2.0,
                    placement.point().y() - f64::from(scroll.client_height()) / 2.0
                        + target.footprint().height() / 2.0,
                );
            }
        }
    });
    view! {
        <div
            node_ref=scroll
            class="controls-viewport-scroll"
            tabindex="0"
            role="region"
            aria-label=t_string!(i18n,floating_controls.canvas)
        >
            <div
                class="controls-device-space"
                style:width=move || format!("{}px", workspace.frame.get().width() * scale.get())
                style:height=move || format!("{}px", workspace.frame.get().height() * scale.get())
            >
                <div
                    class="controls-device"
                    style:width=move || format!("{}px", workspace.frame.get().width())
                    style:transform=move || format!("scale({})", scale.get())
                >
                    <CanvasSurface workspace projection overflow_open scale />
                </div>
            </div>
        </div>
    }
}

#[component]
fn CanvasSurface(
    workspace: Workspace,
    projection: Memo<TerminalControlProjection>,
    overflow_open: RwSignal<bool>,
    scale: Signal<f64>,
) -> impl IntoView {
    let i18n = use_i18n();
    let drag = RwSignal::new(None::<Drag>);
    view! {
        <div
            class="controls-canvas"
            style:height=move || format!("{}px", workspace.frame.get().height())
            data-preview=move || workspace.preview.get().to_string()
            aria-label=t_string!(i18n,floating_controls.canvas)
        >
            <TerminalBackdrop />
            <For
                each=move || {
                    projection
                        .get()
                        .visible()
                        .iter()
                        .map(|placement| placement.target())
                        .collect::<Vec<_>>()
                }
                key=|target| *target
                let:target
            >
                <CanvasControl workspace target projection drag scale />
            </For>
            <Show when=move || !projection.get().overflow().is_empty()>
                <button
                    type="button"
                    class="controls-control controls-overflow"
                    aria-label=t_string!(i18n,floating_controls.overflow)
                    style=move || position_style(
                        projection.get().overflow_point().x(),
                        projection.get().overflow_point().y(),
                        48.0,
                        48.0,
                    )
                    on:click=move |_| overflow_open.set(true)
                >
                    <LucideIcon icon=icondata::LuEllipsis size=22 />
                    <span>{move || projection.get().overflow().len()}</span>
                </button>
            </Show>
            <Show when=move || workspace.variant().placements().is_empty()>
                <div class="controls-empty">
                    <strong>{t_string!(i18n,floating_controls.empty)}</strong>
                    <p>{t_string!(i18n,floating_controls.empty_hint)}</p>
                </div>
            </Show>
        </div>
    }
}
#[component]
fn KeyboardSettings(workspace: Workspace, keyboard_height: Signal<f64>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <details class="controls-keyboard-settings">
            <summary class="controls-keyboard-boundary">
                <LucideIcon icon=icondata::LuKeyboard size=16 />
                <strong>{t_string!(i18n,floating_controls.keyboard_height)}</strong>
                <span>{move || format!("{:.0}px", keyboard_height.get())}</span>
                <LucideIcon icon=icondata::LuChevronDown size=16 />
            </summary>
            <div class="controls-keyboard-height">
                <input
                    type="range"
                    min="0"
                    max=move || (workspace.viewport.get().hidden.height() - 1.0).to_string()
                    step="1"
                    aria-label=t_string!(i18n,floating_controls.keyboard_height)
                    prop:value=move || keyboard_height.get().to_string()
                    on:input=move |event| {
                        if let Ok(height) = event_target_value(&event).parse::<f64>()
                            && height.is_finite()
                        {
                            workspace.viewport.update(|viewport| viewport.keyboard_height = height);
                        }
                    }
                    on:change=move |_| {
                        workspace.calibrate(keyboard_height.get_untracked());
                    }
                />
                <output>{move || format!("{:.0}px", keyboard_height.get())}</output>
                <calibration::KeyboardCalibration workspace />
            </div>
        </details>
    }
}
#[component]
fn EditorTools(workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="controls-tools">
            <ControlLibrary workspace />
            <div class="controls-scale-actions">
                <Button
                    size=ButtonSize::Compact
                    variant=ButtonVariant::Secondary
                    aria_pressed=Signal::derive(move || workspace.viewport.get().fit)
                    on_click=Callback::new(move |()| {
                        workspace.viewport.update(|viewport| viewport.fit = true);
                    })
                >
                    {t_string!(i18n,floating_controls.fit_view)}
                </Button>
                <Button
                    size=ButtonSize::Compact
                    variant=ButtonVariant::Secondary
                    aria_pressed=Signal::derive(move || !workspace.viewport.get().fit)
                    on_click=Callback::new(move |()| {
                        workspace.viewport.update(|viewport| viewport.fit = false);
                    })
                >
                    {t_string!(i18n,floating_controls.actual_size)}
                </Button>
            </div>
            <IconButton
                aria_label=t_string!(i18n,floating_controls.restore)
                disabled=Signal::derive(move || {
                    workspace.variant().placements().is_empty() || workspace.preview.get()
                })
                on_click=Callback::new(move |()| {
                    workspace
                        .edit(|variant| {
                            variant
                                .restore(
                                    workspace.frame.get_untracked(),
                                    screen_frame(workspace.frame.get_untracked()),
                                );
                        });
                    workspace.status.set(t_string!(i18n,floating_controls.restored).to_owned());
                })
            >
                <LucideIcon icon=icondata::LuRotateCcw size=20 />
            </IconButton>
            <Button
                size=ButtonSize::Compact
                variant=ButtonVariant::Secondary
                aria_label=t_string!(i18n,floating_controls.try_label)
                on_click=Callback::new(move |()| {
                    workspace.preview.update(|preview| *preview = !*preview);
                    workspace.selected.set(None);
                })
            >
                <LucideIcon icon=icondata::LuPlay size=16 />
                {move || {
                    if workspace.preview.get() {
                        t_string!(i18n,common.edit)
                    } else {
                        t_string!(i18n,floating_controls.try_preview)
                    }
                }}
            </Button>
        </div>
    }
}
#[component]
fn CanvasControl(
    workspace: Workspace,
    target: TerminalControlTarget,
    projection: Memo<TerminalControlProjection>,
    drag: RwSignal<Option<Drag>>,
    scale: Signal<f64>,
) -> impl IntoView {
    let button = NodeRef::<html::Button>::new();
    let point = Memo::new(move |_| {
        projection
            .get()
            .visible()
            .iter()
            .find(|placement| placement.target() == target)
            .map(|placement| placement.point())
            .unwrap_or_default()
    });
    let displayed = Memo::new(move |_| {
        drag.get().filter(|drag| drag.target == target).map_or_else(
            || (point.get().x(), point.get().y()),
            |drag| (drag.x, drag.y),
        )
    });
    let invalid = Memo::new(move |_| {
        drag.get()
            .filter(|drag| drag.target == target)
            .is_some_and(|drag| !can_move(workspace, target, drag.x, drag.y))
    });
    let footprint = target.footprint();
    view! {
        <div
            class="controls-control-position"
            style=move || {
                position_style(
                    displayed.get().0,
                    displayed.get().1,
                    footprint.width(),
                    footprint.height(),
                )
            }
        >
            <Show
                when=move || !workspace.preview.get()
                fallback=move || view! { <preview::PreviewControl workspace target /> }
            >
                <button
                    node_ref=button
                    type="button"
                    class="controls-control controls-edit-control"
                    aria-label=move || {
                        td_string!(
                            workspace.locale.get(),floating_controls.move_control,label=workspace.label(target)
                        )
                    }
                    aria-pressed=move || (workspace.selected.get() == Some(target)).to_string()
                    data-invalid=move || invalid.get().to_string()
                    data-widget=(footprint.width() > 48.0 || footprint.height() > 48.0)
                        .then_some("true")
                    data-appearance=(target
                        == TerminalControlTarget::Widget(TerminalControlWidget::ArrowKeys))
                        .then_some("arrow-keys")
                    title=move || workspace.label(target)
                    on:click=move |_| workspace.selected.set(Some(target))
                    on:pointerdown=move |event| {
                        if event.button() != 0 || drag.get_untracked().is_some() {
                            return;
                        }
                        event.prevent_default();
                        workspace.selected.set(Some(target));
                        if let Some(button) = button.get_untracked() {
                            let _ = button.focus();
                            let _ = button.set_pointer_capture(event.pointer_id());
                        }
                        let origin = point.get_untracked();
                        drag.set(
                            Some(Drag {
                                target,
                                shown: workspace.shown.get_untracked(),
                                pointer_id: event.pointer_id(),
                                origin,
                                start_x: f64::from(event.client_x()),
                                start_y: f64::from(event.client_y()),
                                x: origin.x(),
                                y: origin.y(),
                            }),
                        );
                    }
                    on:pointermove=move |event| {
                        drag.update(|drag| {
                            if let Some(drag) = drag && drag.target == target
                                && drag.pointer_id == event.pointer_id()
                            {
                                drag.x = ((drag.origin.x()
                                    + (f64::from(event.client_x()) - drag.start_x)
                                        / scale.get_untracked()) / 4.0)
                                    .round() * 4.0;
                                drag.y = ((drag.origin.y()
                                    + (f64::from(event.client_y()) - drag.start_y)
                                        / scale.get_untracked()) / 4.0)
                                    .round() * 4.0;
                            }
                        });
                    }
                    on:pointerup=move |event| {
                        if let Some(current) = drag.get_untracked() && current.target == target
                            && current.pointer_id == event.pointer_id()
                        {
                            if current.shown == workspace.shown.get_untracked()
                                && ((current.x - current.origin.x()).abs() >= 4.0
                                    || (current.y - current.origin.y()).abs() >= 4.0)
                            {
                                move_control(workspace, target, current.x, current.y);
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
                        let Some(direction) = CardinalDirection::from_arrow_key(&event.key()) else {
                            return;
                        };
                        let step = if event.shift_key() {
                            CONTROL_NUDGE_STEP_COARSE_PX
                        } else {
                            CONTROL_NUDGE_STEP_PX
                        };
                        let point = point.get_untracked();
                        let (dx, dy) = direction.offset(step);
                        event.prevent_default();
                        move_control(workspace, target, point.x() + dx, point.y() + dy);
                    }
                >
                    {move || {
                        let item = workspace.presentation(target);
                        match target {
                            TerminalControlTarget::Widget(TerminalControlWidget::ArrowKeys) => {
                                view! { <ArrowKeysPreview /> }.into_any()
                            }
                            _ => {
                                view! { <LucideIcon icon=item.icon color=item.color size=22 /> }
                                    .into_any()
                            }
                        }
                    }}
                    <span class="controls-control-label">{move || workspace.label(target)}</span>
                </button>
            </Show>
        </div>
    }
}
fn can_move(workspace: Workspace, target: TerminalControlTarget, x: f64, y: f64) -> bool {
    TerminalControlPoint::try_new(x, y).is_ok_and(|point| {
        workspace.variant().move_control(
            target,
            point,
            workspace.frame.get(),
            screen_frame(workspace.frame.get_untracked()),
        )
    })
}
fn move_control(workspace: Workspace, target: TerminalControlTarget, x: f64, y: f64) {
    let mut moved = false;
    if let Ok(point) = TerminalControlPoint::try_new(x, y) {
        workspace.edit(|variant| {
            moved = variant.move_control(
                target,
                point,
                workspace.frame.get_untracked(),
                screen_frame(workspace.frame.get_untracked()),
            );
        });
    }
    workspace.status.set(
        if moved {
            td_string!(workspace.locale.get_untracked(), floating_controls.moved)
        } else {
            td_string!(workspace.locale.get_untracked(), floating_controls.rejected)
        }
        .to_owned(),
    );
}
fn position_style(x: f64, y: f64, width: f64, height: f64) -> String {
    format!("transform:translate({x}px,{y}px);width:{width}px;height:{height}px")
}

#[component]
fn TerminalBackdrop() -> impl IntoView {
    view! {
        <pre class="controls-terminal-output" aria-hidden="true">
            <span>"user@mimux ~"</span>
            {"\n$ git status --short\n M src/terminal.rs\n\n$ "}
            <span class="controls-cursor">" "</span>
        </pre>
    }
}

#[component]
fn CanvasCaption(workspace: Workspace, scale: Signal<f64>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="controls-canvas-caption">
            <span>
                {move || {
                    format!(
                        "{:.0} x {:.0} / {:.0}%",
                        workspace.frame.get().width(),
                        workspace.frame.get().height(),
                        scale.get() * 100.0,
                    )
                }}
            </span>
            <span>
                {move || {
                    if workspace.preview.get() {
                        t_string!(i18n,floating_controls.preview)
                    } else {
                        t_string!(i18n,floating_controls.grid)
                    }
                }}
            </span>
        </div>
    }
}

#[component]
fn CanvasPanControls(scroll: NodeRef<html::Div>) -> impl IntoView {
    let i18n = use_i18n();
    let labels = DirectionalInputLabels::new(
        t_string!(i18n, floating_controls.pan_preview),
        t_string!(i18n, floating_controls.pan_up),
        t_string!(i18n, floating_controls.pan_right),
        t_string!(i18n, floating_controls.pan_down),
        t_string!(i18n, floating_controls.pan_left),
    );
    view! {
        <div class="controls-pan-tools">
            <span title=t_string!(
                i18n,floating_controls.pan_hint
            )>{t_string!(i18n,floating_controls.pan_preview)}</span>
            <ArrowKeys
                labels
                repeat_delay_ms=300
                repeat_interval_ms=80
                on_direction_start=Callback::new(move |()| scroll.get_untracked().is_some())
                on_direction=Callback::new(move |direction: CardinalDirection| {
                    if let Some(scroll) = scroll.get_untracked() {
                        let (dx, dy) = direction.offset(CANVAS_PAN_STEP_PX);
                        scroll.scroll_by_with_x_and_y(dx, dy);
                    }
                })
                on_direction_end=Callback::new(|()| {})
            />
        </div>
    }
}
