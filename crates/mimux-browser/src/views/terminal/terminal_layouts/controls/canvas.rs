mod calibration;
mod inspector;
mod preview;

use leptos::{html, prelude::*};
use leptos_i18n::{t_string, td_string};
use leptos_use::{
    UseElementSizeOptions, UseElementSizeReturn, use_element_size, use_element_size_with_options,
};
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
    arrow_keys::ArrowKeysPreview,
    button::{Button, ButtonSize, ButtonVariant},
    icon_button::IconButton,
    lucide_icon::LucideIcon,
};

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
    let header = NodeRef::<html::Div>::new();
    let keybar = NodeRef::<html::Div>::new();
    let UseElementSizeReturn { width, height } = use_element_size(probe);
    let area = use_element_size(scroll);
    let border_box =
        || UseElementSizeOptions::default().box_(web_sys::ResizeObserverBoxOptions::BorderBox);
    let header_height = use_element_size_with_options(header, border_box()).height;
    let keybar_height = use_element_size_with_options(keybar, border_box()).height;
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
    let device_height = Signal::derive(move || {
        workspace.viewport.get().hidden.height() + header_height.get() + keybar_height.get()
    });
    let scale = Signal::derive(move || {
        if workspace.viewport.get().fit {
            (area.width.get() / workspace.viewport.get().hidden.width())
                .min(area.height.get() / device_height.get())
                .clamp(0.01, 1.0)
        } else {
            1.0
        }
    });
    let projection = Memo::new(move |_| workspace.variant().project(workspace.frame.get()));
    let overflow_open = RwSignal::new(false);
    view! {
        <div node_ref=probe class="controls-viewport-probe" aria-hidden="true" />
        <EditorTools workspace keyboard_height />
        <div class="controls-stage">
            <div class="controls-simulator">
                <div node_ref=scroll class="controls-viewport-scroll">
                    <div
                        class="controls-device-space"
                        style:width=move || {
                            format!("{}px", workspace.viewport.get().hidden.width() * scale.get())
                        }
                        style:height=move || format!("{}px", device_height.get() * scale.get())
                    >
                        <div
                            class="controls-device"
                            style:width=move || {
                                format!("{}px", workspace.viewport.get().hidden.width())
                            }
                            style:transform=move || format!("scale({})", scale.get())
                        >
                            <div node_ref=header class="controls-terminal-tab">
                                <LucideIcon icon=icondata::LuTerminal size=15 />
                                <span>"mimux"</span>
                            </div>
                            <CanvasSurface workspace projection overflow_open scale />
                            <div
                                node_ref=keybar
                                class="ui-key-tray controls-keybar-preview"
                                aria-hidden="true"
                            >
                                "Esc   Tab   Ctrl   Alt   Home   End"
                            </div>
                            <Show when=move || workspace.shown.get()>
                                <KeyboardPreview height=keyboard_height />
                            </Show>
                        </div>
                    </div>
                </div>
                <CanvasCaption workspace scale />
            </div>
            <inspector::ControlInspector workspace projection />
        </div>
        <inspector::OverflowControls workspace projection overflow_open />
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
fn KeyboardPreview(height: Signal<f64>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div
            class="controls-keyboard-space"
            data-compact=move || (height.get() < 80.0).to_string()
            style:height=move || format!("{}px", height.get())
        >
            <LucideIcon icon=icondata::LuKeyboard size=26 />
            <strong>{t_string!(i18n,floating_controls.simulated_keyboard)}</strong>
        </div>
    }
}
#[component]
fn EditorTools(workspace: Workspace, keyboard_height: Signal<f64>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="controls-tools">
            <ControlLibrary workspace />
            <span class="controls-count">
                {move || format!("{} / 12", workspace.variant().placements().len())}
            </span>
            <IconButton
                aria_label=t_string!(i18n,floating_controls.fit)
                aria_pressed=Signal::derive(move || Some(workspace.viewport.get().fit))
                on_click=Callback::new(move |()| {
                    workspace.viewport.update(|viewport| viewport.fit = !viewport.fit);
                })
            >
                <LucideIcon icon=icondata::LuScan size=20 />
            </IconButton>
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
        <Show when=move || workspace.shown.get()>
            <div class="controls-keyboard-height">
                <span>{t_string!(i18n,floating_controls.keyboard_height)}</span>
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
        </Show>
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
                        let step = if event.shift_key() { 16.0 } else { 4.0 };
                        let point = point.get_untracked();
                        let (x, y) = match event.key().as_str() {
                            "ArrowLeft" => (point.x() - step, point.y()),
                            "ArrowRight" => (point.x() + step, point.y()),
                            "ArrowUp" => (point.x(), point.y() - step),
                            "ArrowDown" => (point.x(), point.y() + step),
                            _ => return,
                        };
                        event.prevent_default();
                        move_control(workspace, target, x, y);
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
