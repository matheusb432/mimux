//! Keep the application context and class across activity restarts. The update workers attach to
//! the VM from Rust threads, where the default class loader cannot find the app's classes.

use std::sync::OnceLock;

use jni::{
    EnvUnowned, JValue, JavaVM,
    errors::{Error, ThrowRuntimeExAndDefault},
    jni_sig, jni_str,
    objects::{JClass, JObject, JString},
    refs::Global,
    sys::{jint, jlong},
};
use mimux_models::{
    android_app::{AndroidAppRelease, AndroidVersionCode},
    connections::HttpsConnectionOrigin,
};
use mimux_wire::android_app::{RELEASE_PATH, android_app_release_from_json};

use crate::{
    AppUpdate, InstallOutcome, InstallStart, InstalledBuild, UPDATE_REQUEST_TIMEOUT,
    UpdatePortError, UpdatePorts, built_abi,
};

pub(super) static UPDATE: OnceLock<AppUpdate<AndroidUpdatePorts>> = OnceLock::new();

pub(super) struct AndroidUpdatePorts {
    vm: JavaVM,
    class: Global<JClass<'static>>,
    context: Global<JObject<'static>>,
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_mimux_android_Updater_register<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    class: JClass<'caller>,
    context: JObject<'caller>,
    code: jlong,
) {
    super::init_logging();
    let Some(version_code) = u32::try_from(code)
        .ok()
        .and_then(|code| AndroidVersionCode::new(code).ok())
    else {
        log::warn!("cannot check for updates with installed version code {code}");
        return;
    };
    let Some(abi) = built_abi() else {
        log::warn!("no Android updates for this architecture");
        return;
    };
    let outcome = unowned_env.with_env(|env| -> Result<(), Error> {
        if UPDATE.get().is_none() {
            let ports = AndroidUpdatePorts {
                vm: env.get_java_vm()?,
                class: env.new_global_ref(class)?,
                context: env.new_global_ref(context)?,
            };
            UPDATE.get_or_init(|| AppUpdate::new(ports, InstalledBuild { version_code, abi }));
        }
        Ok(())
    });
    outcome.resolve::<ThrowRuntimeExAndDefault>();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_mimux_android_Updater_installFinished(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    status: jint,
) {
    if let Some(update) = UPDATE.get() {
        update.install_finished(match status {
            0 => InstallOutcome::Installed,
            3 => InstallOutcome::Cancelled,
            _ => InstallOutcome::Failed,
        });
    }
}

fn timeout_millis() -> JValue<'static> {
    JValue::Int(jint::try_from(UPDATE_REQUEST_TIMEOUT.as_millis()).unwrap_or(jint::MAX))
}

impl UpdatePorts for AndroidUpdatePorts {
    fn fetch_release(
        &self,
        origin: &HttpsConnectionOrigin,
    ) -> Result<Option<AndroidAppRelease>, UpdatePortError> {
        let url = format!("{}{RELEASE_PATH}", origin.as_str().trim_end_matches('/'));
        let body = self
            .vm
            .attach_current_thread(|env| -> Result<_, Error> {
                let url = env.new_string(url)?;
                let result = env
                    .call_static_method(
                        &*self.class,
                        jni_str!("fetchText"),
                        jni_sig!("(Ljava/lang/String;I)Ljava/lang/String;"),
                        &[JValue::Object(&url), timeout_millis()],
                    )?
                    .l()?;
                let text = env.cast_local::<JString>(result)?;
                Ok((!text.is_null()).then(|| text.to_string()))
            })
            .map_err(|error| UpdatePortError(error.to_string()))?;
        body.map(|text| android_app_release_from_json(text.as_bytes()))
            .transpose()
            .map_err(|error| UpdatePortError(error.to_string()))
    }

    fn install(&self, apk_url: &str) -> Result<InstallStart, UpdatePortError> {
        let committed = self
            .vm
            .attach_current_thread(|env| {
                let url = env.new_string(apk_url)?;
                env.call_static_method(
                    &*self.class,
                    jni_str!("install"),
                    jni_sig!("(Landroid/content/Context;Ljava/lang/String;I)Z"),
                    &[
                        JValue::Object(&self.context),
                        JValue::Object(&url),
                        timeout_millis(),
                    ],
                )?
                .z()
            })
            .map_err(|error| UpdatePortError(error.to_string()))?;
        Ok(if committed {
            InstallStart::Confirming
        } else {
            InstallStart::NeedsPermission
        })
    }
}
