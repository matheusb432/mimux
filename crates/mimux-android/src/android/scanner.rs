//! Android delivers the camera result on its UI thread, while the review belongs to Slint.

use std::cell::Cell;

use jni::{
    EnvUnowned, JavaVM,
    errors::ThrowRuntimeExAndDefault,
    jni_sig, jni_str,
    objects::{JClass, JObject, JString},
};
use slint::android::AndroidApp;

type ScanResult = Result<Option<String>, ()>;
type Review = Box<dyn FnOnce(ScanResult)>;

thread_local! {
    static REVIEW: Cell<Option<Review>> = const { Cell::new(None) };
}

pub(super) fn scan(app: &AndroidApp, review: impl FnOnce(ScanResult) + 'static) {
    if let Some(pending) = REVIEW.take() {
        REVIEW.set(Some(pending));
        return;
    }
    REVIEW.set(Some(Box::new(review)));
    let activity = app.clone();
    app.run_on_java_main_thread(Box::new(move || {
        if let Err(error) = open_camera(&activity) {
            log::warn!("cannot start the QR scanner: {error}");
            finish(Err(()));
        }
    }));
}

fn open_camera(app: &AndroidApp) -> jni::errors::Result<()> {
    JavaVM::singleton()?.attach_current_thread(|env| {
        let raw = app.activity_as_ptr().cast();
        // SAFETY: AndroidApp keeps this global reference alive for the borrow.
        let activity = unsafe { env.as_cast_raw::<JObject>(&raw)? };
        env.call_method(activity, jni_str!("scanComputers"), jni_sig!("()V"), &[])?
            .v()
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_mimux_android_MainActivity_scanFinished<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    text: JString<'caller>,
) {
    let outcome = unowned_env.with_env(|_| -> jni::errors::Result<()> {
        finish(Ok((!text.is_null()).then(|| text.to_string())));
        Ok(())
    });
    outcome.resolve::<ThrowRuntimeExAndDefault>();
}

fn finish(result: ScanResult) {
    if let Err(error) = slint::invoke_from_event_loop(move || {
        if let Some(review) = REVIEW.take() {
            review(result);
        }
    }) {
        log::warn!("cannot deliver the QR scan: {error}");
    }
}
