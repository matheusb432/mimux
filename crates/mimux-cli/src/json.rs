use std::{fmt::Debug, str::FromStr};

use serde::{Deserialize, de::DeserializeOwned};

/// Decodes a command payload into a validated request before command effects.
pub(crate) trait DecodeJson: Clone + Debug {
    type Input: DeserializeOwned;

    fn decode(input: Self::Input) -> Result<Self, String>;
}

#[derive(Clone, Debug)]
pub(crate) struct Json<T>(pub(crate) T);

impl<T: DecodeJson> FromStr for Json<T> {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if !value.trim_start().starts_with('{') {
            return Err("JSON payload must be one object".into());
        }
        let input = serde_json::from_str(value).map_err(|error| error.to_string())?;
        T::decode(input).map(Self)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) enum Field<T> {
    #[default]
    Unchanged,
    Clear,
    Set(T),
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Field<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Option::<T>::deserialize(deserializer).map(|value| match value {
            Some(value) => Self::Set(value),
            None => Self::Clear,
        })
    }
}

impl<T> Field<T> {
    pub(crate) fn set(self, name: &str) -> Result<Option<T>, String> {
        match self {
            Self::Unchanged => Ok(None),
            Self::Set(value) => Ok(Some(value)),
            Self::Clear => Err(format!("{name} cannot be null")),
        }
    }
}
