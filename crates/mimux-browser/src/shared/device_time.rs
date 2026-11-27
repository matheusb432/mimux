//! Moments as the reader's device shows them.

use js_sys::{Array, Intl::DateTimeFormat, Object, Reflect};
use leptos_i18n::Locale as _;
use mimux_i18n::{DeviceTime, Locale};
use mimux_models::RemoteHostTime;
use num_traits::ToPrimitive as _;
use wasm_bindgen::JsValue;

/// Shows each moment in `locale`'s words on the device's 12- or 24-hour clock, with its date
/// unless it is today.
pub(crate) fn device_time(locale: Locale) -> impl Fn(RemoteHostTime) -> DeviceTime {
    move |time| {
        let moment = js_sys::Date::new(&JsValue::from_f64(
            time.unix_millis().to_f64().unwrap_or_default(),
        ));
        let today = js_sys::Date::new_0().to_date_string() == moment.to_date_string();
        let clock = options(&[("hour", "numeric"), ("minute", "2-digit")]);
        // The device's own locale carries its 12- or 24-hour choice, which the app's may not.
        if let Some(hour_cycle) = device_hour_cycle() {
            let _ = Reflect::set(&clock, &"hourCycle".into(), &hour_cycle);
        }
        DeviceTime {
            date: (!today).then(|| {
                format(
                    locale,
                    &options(&[("month", "short"), ("day", "numeric")]),
                    &moment,
                )
            }),
            time: format(locale, &clock, &moment),
        }
    }
}

fn device_hour_cycle() -> Option<JsValue> {
    let resolved =
        DateTimeFormat::new(&Array::new(), &options(&[("hour", "numeric")])).resolved_options();
    Reflect::get(&resolved, &"hourCycle".into())
        .ok()
        .filter(JsValue::is_string)
}

fn format(locale: Locale, options: &Object, moment: &js_sys::Date) -> String {
    let locales = Array::of1(&JsValue::from_str(locale.as_str()));
    DateTimeFormat::new(&locales, options)
        .format()
        .call1(&JsValue::NULL, moment)
        .ok()
        .and_then(|formatted| formatted.as_string())
        .unwrap_or_default()
}

fn options(entries: &[(&str, &str)]) -> Object {
    let options = Object::new();
    for (option, value) in entries {
        let _ = Reflect::set(
            &options,
            &JsValue::from_str(option),
            &JsValue::from_str(value),
        );
    }
    options
}
