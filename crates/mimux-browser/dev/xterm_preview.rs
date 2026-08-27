use std::fmt::Write as _;

use leptos::{html, prelude::*};
use send_wrapper::SendWrapper;
use wasm_bindgen::{JsCast, prelude::*};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = Terminal)]
    type PreviewXterm;

    #[wasm_bindgen(constructor, js_class = "Terminal")]
    fn new_with_options(options: &JsValue) -> PreviewXterm;

    #[wasm_bindgen(method)]
    fn open(this: &PreviewXterm, element: &web_sys::Element);

    #[wasm_bindgen(method, js_name = loadAddon)]
    fn load_addon(this: &PreviewXterm, addon: &JsValue);

    #[wasm_bindgen(method, js_name = write)]
    fn write_with_callback(this: &PreviewXterm, data: &str, callback: &js_sys::Function);

    #[wasm_bindgen(method, js_name = scrollLines)]
    fn scroll_lines(this: &PreviewXterm, lines: i32);

    #[wasm_bindgen(method, js_name = scrollToBottom)]
    fn scroll_to_bottom(this: &PreviewXterm);

    #[wasm_bindgen(method, getter)]
    fn options(this: &PreviewXterm) -> JsValue;

    #[wasm_bindgen(method)]
    fn dispose(this: &PreviewXterm);

    #[wasm_bindgen(js_namespace = FitAddon, js_name = FitAddon)]
    type PreviewFitAddon;

    #[wasm_bindgen(constructor, js_class = "FitAddon.FitAddon")]
    fn new() -> PreviewFitAddon;

    #[wasm_bindgen(method)]
    fn fit(this: &PreviewFitAddon);
}

#[component]
pub fn XtermSmoothScrollExperiment() -> impl IntoView {
    let host = NodeRef::<html::Div>::new();
    let duration_milliseconds = RwSignal::new(0_u16);
    let terminal = RwSignal::new(SendWrapper::new(None::<PreviewXterm>));
    mount_preview_xterm(host, duration_milliseconds, terminal);
    let scroll = scroll_callback(terminal);
    let reset = reset_callback(terminal);

    view! {
        <div class="w-full min-w-0 p-4">
            <div class="mb-3 flex flex-wrap items-center justify-between gap-2">
                <div>
                    <div class="text-sm font-semibold text-text">"xterm smooth scroll"</div>
                    <div class="mt-0.5 text-xs text-dim">
                        "Compare the same local scrollback movement at three durations."
                    </div>
                </div>
                <div
                    class="flex rounded-lg border border-line bg-bg p-0.5"
                    aria-label="Smooth scroll duration"
                >
                    <DurationButton
                        duration_milliseconds=0
                        selected=Signal::derive(move || duration_milliseconds.get() == 0)
                        on_select=Callback::new(move |value| duration_milliseconds.set(value))
                    />
                    <DurationButton
                        duration_milliseconds=80
                        selected=Signal::derive(move || duration_milliseconds.get() == 80)
                        on_select=Callback::new(move |value| duration_milliseconds.set(value))
                    />
                    <DurationButton
                        duration_milliseconds=120
                        selected=Signal::derive(move || duration_milliseconds.get() == 120)
                        on_select=Callback::new(move |value| duration_milliseconds.set(value))
                    />
                </div>
            </div>

            <div class="overflow-hidden rounded-xl border border-line bg-bg shadow-popover">
                <div node_ref=host class="h-56 w-full min-w-0 p-2 font-mono"></div>
            </div>

            <div class="mt-3 flex items-center justify-center gap-2">
                <PreviewAction
                    label="Scroll up 8 lines"
                    on_click=Callback::new(move |()| scroll.run(-8))
                >
                    "Up 8"
                </PreviewAction>
                <PreviewAction
                    label="Scroll down 8 lines"
                    on_click=Callback::new(move |()| scroll.run(8))
                >
                    "Down 8"
                </PreviewAction>
                <PreviewAction label="Return to live output" on_click=reset>
                    "Bottom"
                </PreviewAction>
            </div>
            <div class="mt-2 text-center font-mono text-micro text-dim" aria-live="polite">
                {move || format!("smoothScrollDuration: {} ms", duration_milliseconds.get())}
            </div>
        </div>
    }
}

fn mount_preview_xterm(
    host: NodeRef<html::Div>,
    duration_milliseconds: RwSignal<u16>,
    terminal: RwSignal<SendWrapper<Option<PreviewXterm>>>,
) {
    Effect::new(move |_| {
        let Some(host) = host.get() else {
            return;
        };
        if terminal.with_untracked(|terminal| terminal.is_some()) {
            return;
        }

        let xterm = create_preview_xterm(duration_milliseconds.get_untracked());
        let fit = PreviewFitAddon::new();
        xterm.load_addon(fit.as_ref());
        xterm.open(&host);
        fit.fit();
        write_transcript(&xterm);
        terminal.set(SendWrapper::new(Some(xterm)));
    });

    Effect::new(move |_| {
        let duration_milliseconds = duration_milliseconds.get();
        terminal.with_untracked(|terminal| {
            if let Some(terminal) = terminal.as_ref() {
                set_smooth_scroll_duration(terminal, duration_milliseconds);
            }
        });
    });

    on_cleanup(move || {
        terminal.update(|terminal| {
            let mounted_terminal = std::mem::replace(terminal, SendWrapper::new(None));
            if let Some(terminal) = mounted_terminal.take() {
                terminal.dispose();
            }
        });
    });
}

fn scroll_callback(terminal: RwSignal<SendWrapper<Option<PreviewXterm>>>) -> Callback<i32> {
    Callback::new(move |lines: i32| {
        terminal.with_untracked(|terminal| {
            if let Some(terminal) = terminal.as_ref() {
                terminal.scroll_lines(lines);
            }
        });
    })
}

fn reset_callback(terminal: RwSignal<SendWrapper<Option<PreviewXterm>>>) -> Callback<()> {
    Callback::new(move |()| {
        terminal.with_untracked(|terminal| {
            if let Some(terminal) = terminal.as_ref() {
                terminal.scroll_to_bottom();
            }
        });
    })
}

#[component]
fn DurationButton(
    duration_milliseconds: u16,
    selected: Signal<bool>,
    on_select: Callback<u16>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="min-h-8 rounded-md px-2.5 font-mono text-micro font-semibold text-dim focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
            class:bg-accent=move || selected.get()
            class:text-bg=move || selected.get()
            aria-pressed=move || selected.get().to_string()
            on:click=move |_| on_select.run(duration_milliseconds)
        >
            {format!("{duration_milliseconds} ms")}
        </button>
    }
}

#[component]
fn PreviewAction(children: Children, label: &'static str, on_click: Callback<()>) -> impl IntoView {
    view! {
        <button
            type="button"
            aria-label=label
            class="min-h-9 rounded-lg border border-line bg-surface px-3 text-xs font-semibold text-text hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent active:translate-y-px motion-reduce:transform-none"
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}

fn create_preview_xterm(duration_milliseconds: u16) -> PreviewXterm {
    let options = js_sys::Object::new();
    set_option(
        &options,
        "fontFamily",
        &JsValue::from_str("'Maple Mono',monospace"),
    );
    set_option(&options, "fontSize", &JsValue::from_f64(11.0));
    set_option(&options, "fontWeight", &JsValue::from_str("500"));
    set_option(&options, "lineHeight", &JsValue::from_f64(1.2));
    set_option(&options, "scrollback", &JsValue::from_f64(5000.0));
    set_option(&options, "disableStdin", &JsValue::TRUE);
    set_option(
        &options,
        "smoothScrollDuration",
        &JsValue::from_f64(f64::from(duration_milliseconds)),
    );

    let theme = js_sys::Object::new();
    set_option(&theme, "background", &JsValue::from_str("#1f2430"));
    set_option(&theme, "foreground", &JsValue::from_str("#f5f2ed"));
    set_option(&theme, "cursor", &JsValue::from_str("#f47700"));
    set_option(&theme, "selectionBackground", &JsValue::from_str("#3a4151"));
    set_option(&options, "theme", theme.as_ref());

    PreviewXterm::new_with_options(&options.into())
}

fn set_smooth_scroll_duration(terminal: &PreviewXterm, duration_milliseconds: u16) {
    let _ = js_sys::Reflect::set(
        &terminal.options(),
        &JsValue::from_str("smoothScrollDuration"),
        &JsValue::from_f64(f64::from(duration_milliseconds)),
    );
}

fn set_option(options: &js_sys::Object, name: &str, value: &JsValue) {
    let _ = js_sys::Reflect::set(options, &JsValue::from_str(name), value);
}

fn write_transcript(terminal: &PreviewXterm) {
    let mut transcript = String::new();
    for line in 1..=180 {
        let _ = write!(
            transcript,
            "\u{1b}[38;5;244m{line:03}\u{1b}[0m  /srv/mimux/session  terminal output row {line}\r\n"
        );
    }
    let terminal_value = <PreviewXterm as AsRef<JsValue>>::as_ref(terminal).clone();
    let terminal_after_write = terminal_value.unchecked_into::<PreviewXterm>();
    let callback = Closure::once_into_js(move || terminal_after_write.scroll_to_bottom());
    terminal.write_with_callback(&transcript, callback.unchecked_ref());
}
