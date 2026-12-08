use std::{fmt, marker::PhantomData, str::FromStr};

use codee::string::FromToStringCodec;
use leptos::prelude::*;
use leptos_use_storage::{UseStorageOptions, use_local_storage, use_local_storage_with_options};
use wasm_bindgen::JsValue;

pub(crate) fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window().and_then(|window| window.local_storage().ok().flatten())
}

/// Binds a persistent browser key to the value decoded at its owning boundary.
pub(crate) struct BrowserStorageKey<T> {
    name: &'static str,
    value: PhantomData<fn() -> T>,
}

/// Unvalidated storage text branded with the value it will be repaired into.
pub(crate) struct RawStorageValue<T> {
    raw: String,
    value: PhantomData<fn() -> T>,
}

impl<T> RawStorageValue<T> {
    pub(crate) fn new(raw: String) -> Self {
        Self {
            raw,
            value: PhantomData,
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.raw
    }
}

impl<T> Clone for RawStorageValue<T> {
    fn clone(&self) -> Self {
        Self::new(self.raw.clone())
    }
}

impl<T> Default for RawStorageValue<T> {
    fn default() -> Self {
        Self::new(String::new())
    }
}

impl<T> PartialEq for RawStorageValue<T> {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}

impl<T> fmt::Display for RawStorageValue<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.raw)
    }
}

impl<T> FromStr for RawStorageValue<T> {
    type Err = !;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Ok(Self::new(raw.to_owned()))
    }
}

impl<T> BrowserStorageKey<T> {
    pub(crate) const fn new(name: &'static str) -> Self {
        Self {
            name,
            value: PhantomData,
        }
    }

    #[cfg(test)]
    pub(crate) const fn name(&self) -> &'static str {
        self.name
    }

    pub(crate) fn read(&self, storage: &web_sys::Storage) -> Result<Option<T>, JsValue>
    where
        T: FromStr,
    {
        storage
            .get_item(self.name)
            .map(|value| value.and_then(|value| value.parse().ok()))
    }

    pub(crate) fn write(&self, storage: &web_sys::Storage, value: &T) -> Result<(), JsValue>
    where
        T: ToString,
    {
        storage.set_item(self.name, &value.to_string())
    }

    pub(crate) fn remove(&self, storage: &web_sys::Storage) -> Result<(), JsValue> {
        storage.remove_item(self.name)
    }
}

impl<T> BrowserStorageKey<T>
where
    T: Clone + Default + PartialEq + Send + Sync + FromStr + ToString + 'static,
{
    pub(crate) fn use_value(&self) -> (Signal<T>, WriteSignal<T>) {
        let (value, set_value, _) = use_local_storage::<T, FromToStringCodec>(self.name);
        (value, set_value)
    }
}

impl<T> BrowserStorageKey<T>
where
    T: Clone + PartialEq + Send + Sync + FromStr + ToString + 'static,
{
    pub(crate) fn use_value_with_options(
        &self,
        options: UseStorageOptions<T, (), T::Err>,
    ) -> (Signal<T>, WriteSignal<T>) {
        let (value, set_value, _) =
            use_local_storage_with_options::<T, FromToStringCodec>(self.name, options);
        (value, set_value)
    }
}
