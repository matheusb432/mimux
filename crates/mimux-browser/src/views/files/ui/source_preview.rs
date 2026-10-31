//! Wrapped, line-numbered, syntax-colored text preview that mounts only the
//! rows near the viewport.

use std::sync::Arc;

use leptos::{
    html,
    leptos_dom::helpers::{AnimationFrameRequestHandle, request_animation_frame_with_handle},
    prelude::*,
};
use leptos_i18n::{t_string, td_string};
use leptos_use_element_size::use_element_size;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use crate::{
    shared::{
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            select::{Select, SelectOption},
        },
        zoom::{ZoomFocus, ZoomGesture, use_zoom_gestures},
    },
    views::files::{
        source_document::SourceDocument,
        source_layout::{SourceLayout, SourceMetrics, gutter_columns, row_html},
        source_preferences::{
            SOURCE_PREFERENCES, SourceFontSize, SourcePreferences, SourceWrapMode,
        },
    },
};

/// Measures one monospace cell. Several characters average out subpixel
/// rounding while staying narrower than a phone viewport.
const PROBE_TEXT: &str = "0000000000000000";

#[component]
pub(super) fn SourcePreview(document: Arc<SourceDocument>) -> impl IntoView {
    let i18n = use_i18n();
    let (preferences, set_preferences) = SOURCE_PREFERENCES.use_value();
    let scroll = NodeRef::<html::Div>::new();
    let probe = NodeRef::<html::Div>::new();
    let canvas = NodeRef::<html::Div>::new();
    let probe_size = use_element_size(probe);
    let viewport_size = use_element_size(scroll);
    let scroll_top_px = RwSignal::new(0.0);
    let gutter_columns = gutter_columns(document.line_count());
    let metrics = Memo::new(move |_| {
        SourceMetrics::from_probe(
            probe_size.width.get(),
            probe_size.height.get(),
            PROBE_TEXT.len(),
        )
    });
    let wrap = Memo::new(move |_| {
        let width_px = viewport_size.width.get();
        if width_px <= 0.0 {
            return None;
        }
        metrics.get().map(|metrics| {
            (
                (preferences.get().wrap_mode == SourceWrapMode::Wrap)
                    .then(|| metrics.wrap_columns(width_px, gutter_columns)),
                metrics.rows_max(),
            )
        })
    });
    let layout_document = Arc::clone(&document);
    let layout = Memo::new_with_compare(
        move |_| {
            wrap.get().map(|(columns, rows_max)| {
                Arc::new(match columns {
                    Some(columns) => SourceLayout::new(&layout_document, columns, rows_max),
                    None => SourceLayout::unwrapped(&layout_document, rows_max),
                })
            })
        },
        |_, _| true,
    );
    preserve_source_anchor(layout, metrics, scroll, scroll_top_px);
    zoom_source_font_size(scroll, canvas, preferences, set_preferences);

    view! {
        <SourceReadingControls preferences set_preferences />
        <Show when=move || layout.get().is_some_and(|layout| layout.unwrapped_fallback())>
            <p class="files-source-reading-notice">
                {move || t_string!(i18n, files.long_lines_wrap)}
            </p>
        </Show>
        <div
            node_ref=scroll
            data-testid=test_ids::FILES_SOURCE_PREVIEW.value()
            class="files-source-preview"
            style=move || {
                format!(
                    "--files-source-gutter: {gutter_columns}ch; font-size: {}px; line-height: 1.5",
                    preferences.get().font_size.px(),
                )
            }
            on:scroll=move |_| {
                if let Some(scroll) = scroll.get_untracked() {
                    scroll_top_px.set(f64::from(scroll.scroll_top()));
                }
            }
        >
            <div node_ref=probe class="files-source-probe" aria-hidden="true">
                {PROBE_TEXT}
            </div>
            {move || {
                layout
                    .get()
                    .map(|layout| {
                        view! {
                            <SourceRows
                                canvas
                                document=Arc::clone(&document)
                                layout
                                metrics
                                viewport_height_px=viewport_size.height
                                scroll_top_px
                            />
                        }
                    })
            }}
        </div>
    }
}

/// Pinches preview their size with a transform and change the saved text size on release, since
/// re-wrapping mid-gesture would replace the rows receiving the touches. Ctrl+wheel steps change
/// the size directly.
fn zoom_source_font_size(
    scroll: NodeRef<html::Div>,
    canvas: NodeRef<html::Div>,
    preferences: Signal<SourcePreferences>,
    set_preferences: WriteSignal<SourcePreferences>,
) {
    let font_px_start = StoredValue::new(None::<f64>);
    let font_px_pinched = StoredValue::new(None::<f64>);
    let font_px_continuous = StoredValue::new(0.0_f64);
    let font_px_saved = move || f64::from(preferences.get_untracked().font_size.px());
    let clamp_font_px = |font_px: f64| {
        font_px.clamp(
            f64::from(SourceFontSize::Px10.px()),
            f64::from(SourceFontSize::Px28.px()),
        )
    };
    let apply_font_px = move |font_px: f64| {
        font_px_continuous.set_value(font_px);
        let font_size = SourceFontSize::nearest_to_px(font_px);
        let current = preferences.get_untracked();
        if font_size != current.font_size {
            set_preferences.set(SourcePreferences {
                font_size,
                ..current
            });
        }
    };
    let preview_scale = move |scale: Option<(f64, ZoomFocus)>| {
        let (Some(scroll), Some(canvas)) = (scroll.get_untracked(), canvas.get_untracked()) else {
            return;
        };
        let style = web_sys::HtmlElement::style(&canvas);
        let Some((scale, focus)) = scale else {
            let _ = style.remove_property("transform");
            let _ = style.remove_property("transform-origin");
            return;
        };
        let scroll_rect = scroll.get_bounding_client_rect();
        let canvas_rect = canvas.get_bounding_client_rect();
        let _ = style.set_property(
            "transform-origin",
            &format!(
                "{}px {}px",
                scroll_rect.left() + focus.x_px - canvas_rect.left(),
                scroll_rect.top() + focus.y_px - canvas_rect.top(),
            ),
        );
        let _ = style.set_property("transform", &format!("scale({scale})"));
    };
    use_zoom_gestures(
        scroll,
        Callback::new(move |gesture| match gesture {
            ZoomGesture::PinchStarted => {
                font_px_start.set_value(Some(font_px_saved()));
                font_px_pinched.set_value(None);
            }
            ZoomGesture::Pinched {
                ratio_from_start,
                focus,
            } => {
                if let Some(font_px_start) = font_px_start.get_value() {
                    let font_px = clamp_font_px(font_px_start * ratio_from_start);
                    font_px_pinched.set_value(Some(font_px));
                    preview_scale(Some((font_px / font_px_start, focus)));
                }
            }
            ZoomGesture::PinchEnded => {
                font_px_start.set_value(None);
                preview_scale(None);
                if let Some(font_px) = font_px_pinched.try_update_value(Option::take).flatten() {
                    apply_font_px(font_px);
                }
            }
            ZoomGesture::Stepped { ratio, .. } => {
                // Restart from the saved size after the select changed it.
                let font_px = font_px_continuous.get_value();
                let font_px = if SourceFontSize::nearest_to_px(font_px)
                    == preferences.get_untracked().font_size
                {
                    font_px
                } else {
                    font_px_saved()
                };
                apply_font_px(clamp_font_px(font_px * ratio));
            }
            ZoomGesture::DoubleTapped { .. } => {}
        }),
    );
}

fn preserve_source_anchor(
    layout: Memo<Option<Arc<SourceLayout>>>,
    metrics: Memo<Option<SourceMetrics>>,
    scroll: NodeRef<html::Div>,
    scroll_top_px: RwSignal<f64>,
) {
    let pending = StoredValue::new(None::<AnimationFrameRequestHandle>);
    // Re-wrapping moves every row, so keep the first visible line at the top.
    Effect::new(
        move |previous: Option<Option<(Arc<SourceLayout>, SourceMetrics)>>| {
            let current = layout.get().zip(metrics.get_untracked());
            if let Some(frame) = pending.get_value() {
                frame.cancel();
                pending.set_value(None);
            }
            if let (Some(Some((previous, previous_metrics))), Some((current, metrics))) =
                (previous, current.as_ref())
                && let Some(row) =
                    previous.row(previous_metrics.row_at(scroll_top_px.get_untracked()))
            {
                let row = current.first_row_of_line(row.line());
                let scroll_top_target = metrics.row_top_px(row);
                let restore = move || {
                    pending.set_value(None);
                    restore_source_anchor(scroll, scroll_top_px, scroll_top_target);
                };
                // The new canvas must be mounted before setting an offset beyond its old height.
                match request_animation_frame_with_handle(restore) {
                    Ok(frame) => pending.set_value(Some(frame)),
                    Err(_) => restore(),
                }
            }
            current
        },
    );
    on_cleanup(move || {
        if let Some(Some(frame)) = pending.try_get_value() {
            frame.cancel();
        }
    });
}

fn restore_source_anchor(
    scroll: NodeRef<html::Div>,
    scroll_top_px: RwSignal<f64>,
    scroll_top_target: i32,
) {
    let Some(scroll) = scroll.get_untracked() else {
        return;
    };
    scroll.set_scroll_top(scroll_top_target);
    scroll_top_px.set(f64::from(scroll.scroll_top()));
}

#[component]
fn SourceReadingControls(
    preferences: Signal<SourcePreferences>,
    set_preferences: WriteSignal<SourcePreferences>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="files-source-controls">
            <span class="files-source-size-label">{move || t_string!(i18n, files.text_size)}</span>
            <div class="files-source-size-select">
                <Select
                    aria_label=Signal::derive(move || t_string!(i18n, files.text_size).to_owned())
                    options=Signal::derive(|| {
                        SourceFontSize::ALL
                            .into_iter()
                            .map(|size| SelectOption::new(
                                size.px().to_string(),
                                format!("{} px", size.px()),
                                false,
                            ))
                            .collect()
                    })
                    selected_value=Signal::derive(move || {
                        preferences.get().font_size.px().to_string()
                    })
                    on_change=Callback::new(move |value: String| {
                        if let Some(font_size) = SourceFontSize::from_px_value(&value) {
                            set_preferences
                                .set(SourcePreferences {
                                    font_size,
                                    ..preferences.get_untracked()
                                });
                        }
                    })
                />
            </div>
            <Button
                variant=ButtonVariant::Ghost
                size=ButtonSize::Compact
                aria_pressed=Signal::derive(move || {
                    preferences.get().wrap_mode == SourceWrapMode::Wrap
                })
                on_click=Callback::new(move |()| {
                    let mut next = preferences.get_untracked();
                    next.wrap_mode = next.wrap_mode.toggled();
                    set_preferences.set(next);
                })
            >
                {move || match preferences.get().wrap_mode {
                    SourceWrapMode::Wrap => t_string!(i18n, files.wrap_on),
                    SourceWrapMode::Scroll => t_string!(i18n, files.wrap_off),
                }}
            </Button>
        </div>
    }
}

#[component]
fn SourceRows(
    canvas: NodeRef<html::Div>,
    document: Arc<SourceDocument>,
    layout: Arc<SourceLayout>,
    metrics: Memo<Option<SourceMetrics>>,
    viewport_height_px: Signal<f64>,
    scroll_top_px: RwSignal<f64>,
) -> impl IntoView {
    let i18n = use_i18n();
    let row_count = layout.row_count();
    let line_count = document.line_count();
    let truncated_after_line = layout.truncated_after_line(&document);
    let width = layout
        .columns_unwrapped()
        .map(|columns| format!("calc({columns}ch + var(--files-source-gutter))"));
    let mounted = Memo::new(move |_| {
        metrics.get().map_or(0..0, |metrics| {
            metrics.mounted_rows(scroll_top_px.get(), viewport_height_px.get(), row_count)
        })
    });
    let height_px = move |rows| {
        metrics
            .get()
            .map_or(0.0, |metrics| metrics.rows_height_px(rows))
    };

    view! {
        <div
            node_ref=canvas
            class="files-source-canvas"
            style:width=width
            style:height=move || format!("{}px", height_px(row_count))
        >
            <div
                class="files-source-window"
                style:transform=move || {
                    format!("translateY({}px)", height_px(mounted.get().start))
                }
            >
                <For
                    each=move || mounted.get()
                    key=|index| *index
                    children=move |index| source_row(&document, &layout, index)
                />
            </div>
        </div>
        {truncated_after_line
            .map(|line| {
                view! {
                    <p class="files-source-truncated">
                        {move || {
                            td_string!(
                                i18n.get_locale(), files.preview_truncated, line = line, total =
                                line_count
                            )
                        }}
                    </p>
                }
            })}
    }
}

fn source_row(
    document: &SourceDocument,
    layout: &SourceLayout,
    index: usize,
) -> Option<impl IntoView + use<>> {
    let row = layout.row(index)?;
    Some(view! {
        <div
            class="files-source-row"
            data-line-number=row.line_number().map(|number| number.to_string())
        >
            <span
                class="files-source-code"
                style:padding-left=format!("{}ch", row.indent_columns())
                inner_html=row_html(document, row)
            ></span>
        </div>
    })
}
