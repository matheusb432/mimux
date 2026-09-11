use std::fmt::Write as _;

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;

use crate::shared::{
    toast::toast_context::ToastContext,
    ui::{card::Card, note::Note, settings_row::SettingsRow},
};

#[component]
pub(super) fn LayoutDiagnostics() -> impl IntoView {
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let report = RwSignal::new(None::<String>);
    let pending = RwSignal::new(false);
    let copy = Callback::new(move |()| {
        let Ok(text) = capture_layout_report() else {
            toasts.error(t_string!(i18n, system_settings.layout_report_failed));
            return;
        };
        report.set(Some(text.clone()));
        let Some(window) = web_sys::window().filter(web_sys::Window::is_secure_context) else {
            toasts.warning(t_string!(i18n, system_settings.layout_report_copy_failed));
            return;
        };
        let request = window.navigator().clipboard().write_text(&text);
        pending.set(true);
        leptos::task::spawn_local(async move {
            let write = JsFuture::from(request);
            let timeout = gloo_timers::future::TimeoutFuture::new(5_000);
            futures_util::pin_mut!(write, timeout);
            let copied = matches!(
                futures_util::future::select(write, timeout).await,
                futures_util::future::Either::Left((Ok(_), _))
            );
            if pending.is_disposed() {
                return;
            }
            pending.set(false);
            if copied {
                toasts.success(t_string!(i18n, system_settings.layout_report_copied));
            } else {
                toasts.warning(t_string!(i18n, system_settings.layout_report_copy_failed));
            }
        });
    });

    view! {
        <Card>
            <SettingsRow on_click=copy disabled=pending aria_busy=pending>
                {move || t_string!(i18n, system_settings.layout_report_copy)}
            </SettingsRow>
        </Card>
        <Note>{move || t_string!(i18n, system_settings.layout_report_hint)}</Note>
        <Show when=move || report.get().is_some()>
            <pre
                aria-label=move || t_string!(i18n, system_settings.layout_report_label)
                tabindex="0"
                class="max-h-72 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-bg2 p-3 font-mono text-xs text-text select-text"
            >
                {move || report.get().unwrap_or_default()}
            </pre>
        </Show>
    }
}

fn capture_layout_report() -> Result<String, JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("window unavailable"))?;
    let document = window
        .document()
        .ok_or_else(|| JsValue::from_str("document unavailable"))?;
    let body = document
        .body()
        .ok_or_else(|| JsValue::from_str("body unavailable"))?;
    let probe = document
        .create_element("div")?
        .dyn_into::<web_sys::HtmlElement>()?;
    probe.set_attribute(
        "style",
        "position:fixed;inset:0;width:0;visibility:hidden;pointer-events:none;box-sizing:border-box;overflow:hidden",
    )?;
    body.append_child(&probe)?;
    let result = report_with_probe(&window, &document, &probe);
    probe.remove();
    result
}

fn report_with_probe(
    window: &web_sys::Window,
    document: &web_sys::Document,
    probe: &web_sys::HtmlElement,
) -> Result<String, JsValue> {
    let screen = window.screen()?;
    let mut report = format!(
        "Mimux layout report v1\nuserAgent: {}\nscreen: {} x {}\navailableScreen: {} x {}\ndevicePixelRatio: {}\ninnerSize: {:?} x {:?}\nouterSize: {:?} x {:?}\nwindowScroll: {}, {}\n",
        window.navigator().user_agent()?,
        screen.width()?,
        screen.height()?,
        screen.avail_width()?,
        screen.avail_height()?,
        window.device_pixel_ratio(),
        window.inner_width()?.as_f64(),
        window.inner_height()?.as_f64(),
        window.outer_width()?.as_f64(),
        window.outer_height()?.as_f64(),
        window.scroll_x()?,
        window.scroll_y()?,
    );
    for mode in ["standalone", "fullscreen", "browser"] {
        let matches = window
            .match_media(&format!("(display-mode: {mode})"))?
            .is_some_and(|query| query.matches());
        let _ = writeln!(report, "displayMode.{mode}: {matches}");
    }
    if let Some(viewport) = window.visual_viewport() {
        let _ = writeln!(
            report,
            "visualViewport: {} x {}; offset={},{}; page={},{}; scale={}",
            viewport.width(),
            viewport.height(),
            viewport.offset_left(),
            viewport.offset_top(),
            viewport.page_left(),
            viewport.page_top(),
            viewport.scale(),
        );
    }
    let _ = writeln!(
        report,
        "fixedInsetHeight: {}",
        probe.get_bounding_client_rect().height()
    );
    for unit in ["100vh", "100dvh", "100svh", "100lvh"] {
        probe.style().set_property("height", unit)?;
        let _ = writeln!(
            report,
            "{unit}: {}",
            probe.get_bounding_client_rect().height()
        );
    }
    probe.style().set_property(
        "padding",
        "env(safe-area-inset-top) env(safe-area-inset-right) env(safe-area-inset-bottom) env(safe-area-inset-left)",
    )?;
    if let Some(style) = window.get_computed_style(probe)? {
        let _ = writeln!(report, "safeArea: {}", style.get_property_value("padding")?);
    }
    probe.style().set_property("display", "none")?;
    for selector in [
        "html",
        "body",
        "#app",
        ".ui-screen",
        ".ui-app-bar",
        ".application-tab-bar",
    ] {
        if let Some(element) = document.query_selector(selector)? {
            report.push_str(&element_report(window, selector, &element)?);
        }
    }
    if let Some(root) = document.document_element()
        && let Some(style) = window.get_computed_style(&root)?
    {
        for property in [
            "--keyboard-viewport-height",
            "--software-keyboard-inset-height",
        ] {
            let _ = writeln!(
                report,
                "{property}: {}",
                style.get_property_value(property)?
            );
        }
    }
    Ok(report)
}

fn element_report(
    window: &web_sys::Window,
    name: &str,
    element: &web_sys::Element,
) -> Result<String, JsValue> {
    let bounds = element.get_bounding_client_rect();
    let mut report = format!(
        "{name}: top={}, bottom={}, height={}, clientHeight={}, scrollHeight={}, scrollTop={}\n",
        bounds.top(),
        bounds.bottom(),
        bounds.height(),
        element.client_height(),
        element.scroll_height(),
        element.scroll_top(),
    );
    if let Some(style) = window.get_computed_style(element)? {
        for property in [
            "position",
            "height",
            "max-height",
            "padding-top",
            "padding-bottom",
            "transform",
        ] {
            let _ = writeln!(
                report,
                "  {property}: {}",
                style.get_property_value(property)?
            );
        }
    }
    Ok(report)
}
