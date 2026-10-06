use std::collections::HashMap;

use leptos_forms_rs::{
    FieldMetadata, Form, ValidationErrors,
    core::types::{FieldType, FieldValue},
};
use mimux_models::{
    TerminalActionAppearance, TerminalActionConfiguration, TerminalActionDefinition,
    TerminalActionIcon, TerminalActionLabel, TerminalActionLabelError, TerminalActionText,
    TerminalActionTextError, TerminalKeyCombination, TerminalKeyCombinationKey,
    TerminalKeyCombinationModifier, TerminalTextAction, rgb_color::RgbColor,
};
use serde::{Deserialize, Serialize};

use crate::shared::ui::key_combination_picker::{KeyCombination, KeyCombinationModifier};

pub(super) const LABEL_FIELD: &str = "label";
pub(super) const ICON_FIELD: &str = "icon_id";
pub(super) const COLOR_FIELD: &str = "color_override";
pub(super) const DEFINITION_KIND_FIELD: &str = "definition_kind";
pub(super) const COMBINATION_KEY_FIELD: &str = "combination_key";
pub(super) const COMBINATION_MODIFIER_FIELD: &str = "combination_modifier";
pub(super) const TEXT_FIELD: &str = "text";
pub(super) const SUBMIT_TEXT_FIELD: &str = "submit_text";

pub(super) const INVALID_LABEL: &str = "invalid_label";
pub(super) const LABEL_TOO_LONG: &str = "label_too_long";
const INVALID_ICON: &str = "invalid_icon";
const INVALID_COLOR: &str = "invalid_color";
const MISSING_COMBINATION: &str = "missing_combination";
const INVALID_COMBINATION: &str = "invalid_combination";
const MISSING_TEXT: &str = "missing_text";
pub(super) const INVALID_TEXT: &str = "invalid_text";
pub(super) const TEXT_TOO_LONG: &str = "text_too_long";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) enum ActionDefinitionKind {
    Shortcut,
    Text,
}

impl ActionDefinitionKind {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Shortcut => "shortcut",
            Self::Text => "text",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "shortcut" => Some(Self::Shortcut),
            "text" => Some(Self::Text),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
enum ActionFormCombinationModifier {
    Control,
    Alt,
}

impl ActionFormCombinationModifier {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Alt => "alt",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "control" => Some(Self::Control),
            "alt" => Some(Self::Alt),
            _ => None,
        }
    }
}

impl From<KeyCombinationModifier> for ActionFormCombinationModifier {
    fn from(value: KeyCombinationModifier) -> Self {
        match value {
            KeyCombinationModifier::Control => Self::Control,
            KeyCombinationModifier::Alt => Self::Alt,
        }
    }
}

impl From<ActionFormCombinationModifier> for KeyCombinationModifier {
    fn from(value: ActionFormCombinationModifier) -> Self {
        match value {
            ActionFormCombinationModifier::Control => Self::Control,
            ActionFormCombinationModifier::Alt => Self::Alt,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ActionConfigurationError {
    InvalidLabel,
    LabelTooLong,
    InvalidIcon,
    InvalidColor,
    MissingCombination,
    InvalidCombination,
    MissingText,
    InvalidText,
    TextTooLong,
    MissingPreservedDefinition,
}

impl ActionConfigurationError {
    const fn field_name(self) -> &'static str {
        match self {
            Self::InvalidLabel | Self::LabelTooLong => LABEL_FIELD,
            Self::InvalidIcon => ICON_FIELD,
            Self::InvalidColor => COLOR_FIELD,
            Self::MissingCombination | Self::InvalidCombination => COMBINATION_KEY_FIELD,
            Self::MissingText | Self::InvalidText | Self::TextTooLong => TEXT_FIELD,
            Self::MissingPreservedDefinition => DEFINITION_KIND_FIELD,
        }
    }

    const fn code(self) -> &'static str {
        match self {
            Self::InvalidLabel => INVALID_LABEL,
            Self::LabelTooLong => LABEL_TOO_LONG,
            Self::InvalidIcon => INVALID_ICON,
            Self::InvalidColor => INVALID_COLOR,
            Self::MissingCombination => MISSING_COMBINATION,
            Self::InvalidCombination | Self::MissingPreservedDefinition => INVALID_COMBINATION,
            Self::MissingText => MISSING_TEXT,
            Self::InvalidText => INVALID_TEXT,
            Self::TextTooLong => TEXT_TOO_LONG,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(super) struct ActionFormValues {
    label: String,
    icon_id: String,
    color_override: String,
    definition_kind: ActionDefinitionKind,
    combination_key: String,
    combination_modifier: ActionFormCombinationModifier,
    text: String,
    submit_text: bool,
    definition_preserved: bool,
}

impl ActionFormValues {
    fn new() -> Self {
        Self {
            label: String::new(),
            icon_id: "terminal".to_owned(),
            color_override: String::new(),
            definition_kind: ActionDefinitionKind::Shortcut,
            combination_key: String::new(),
            combination_modifier: ActionFormCombinationModifier::Control,
            text: String::new(),
            submit_text: false,
            definition_preserved: false,
        }
    }

    pub(super) fn label_input(&self) -> &str {
        &self.label
    }

    pub(super) fn icon_id_input(&self) -> &str {
        &self.icon_id
    }

    pub(super) const fn definition_kind(&self) -> ActionDefinitionKind {
        self.definition_kind
    }

    pub(super) fn combination(&self) -> Option<KeyCombination> {
        let mut characters = self.combination_key.chars();
        let key = characters.next()?;
        if characters.next().is_some() {
            return None;
        }
        KeyCombination::try_new(key, self.combination_modifier.into()).ok()
    }

    pub(super) fn text_input(&self) -> &str {
        &self.text
    }

    pub(super) const fn submit_text(&self) -> bool {
        self.submit_text
    }

    fn set_combination(&mut self, combination: KeyCombination) {
        self.combination_key = combination.key().to_string();
        self.combination_modifier = combination.modifier().into();
    }

    pub(super) fn configuration(
        &self,
        preserved_definition: Option<&TerminalActionDefinition>,
    ) -> Result<TerminalActionConfiguration, ActionConfigurationError> {
        let label = self.validated_label()?;
        let icon = self.validated_icon()?;
        let definition = match self.validated_definition()? {
            Some(definition) => definition,
            None => preserved_definition
                .cloned()
                .ok_or(ActionConfigurationError::MissingPreservedDefinition)?,
        };
        Ok(
            TerminalActionConfiguration::with_default_appearance(definition).with_appearance(Some(
                TerminalActionAppearance::new(label, icon, self.validated_color()?),
            )),
        )
    }

    fn validated_label(&self) -> Result<Option<TerminalActionLabel>, ActionConfigurationError> {
        match TerminalActionLabel::try_new(self.label.clone()) {
            Ok(label) => Ok(Some(label)),
            Err(TerminalActionLabelError::Empty) => Ok(None),
            Err(TerminalActionLabelError::TooLong) => Err(ActionConfigurationError::LabelTooLong),
            Err(TerminalActionLabelError::ControlCharacter) => {
                Err(ActionConfigurationError::InvalidLabel)
            }
        }
    }

    pub(super) fn validated_color(&self) -> Result<Option<RgbColor>, ActionConfigurationError> {
        if self.color_override.is_empty() {
            return Ok(None);
        }
        RgbColor::try_new(&self.color_override)
            .map(Some)
            .map_err(|_| ActionConfigurationError::InvalidColor)
    }

    fn validated_icon(&self) -> Result<TerminalActionIcon, ActionConfigurationError> {
        TerminalActionIcon::try_new(self.icon_id.clone())
            .map_err(|_| ActionConfigurationError::InvalidIcon)
    }

    fn validated_definition(
        &self,
    ) -> Result<Option<TerminalActionDefinition>, ActionConfigurationError> {
        if self.definition_preserved {
            return Ok(None);
        }
        match self.definition_kind {
            ActionDefinitionKind::Shortcut => {
                build_keypress_definition(self.combination()).map(Some)
            }
            ActionDefinitionKind::Text => {
                build_text_definition(&self.text, self.submit_text).map(Some)
            }
        }
    }

    fn validation_errors(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        for error in [
            self.validated_label().map(|_| ()),
            self.validated_icon().map(|_| ()),
            self.validated_color().map(|_| ()),
            self.validated_definition().map(|_| ()),
        ]
        .into_iter()
        .filter_map(Result::err)
        {
            errors.add_field_error(error.field_name(), error.code().to_owned());
        }
        errors
    }
}

impl Form for ActionFormValues {
    fn field_metadata() -> Vec<FieldMetadata> {
        [
            (LABEL_FIELD, FieldType::Text, false),
            (ICON_FIELD, FieldType::Text, true),
            (COLOR_FIELD, FieldType::Text, false),
            (DEFINITION_KIND_FIELD, FieldType::Text, true),
            (COMBINATION_KEY_FIELD, FieldType::Text, false),
            (COMBINATION_MODIFIER_FIELD, FieldType::Text, false),
            (TEXT_FIELD, FieldType::Text, false),
            (SUBMIT_TEXT_FIELD, FieldType::Boolean, false),
        ]
        .into_iter()
        .map(|(name, field_type, is_required)| FieldMetadata {
            name: name.to_owned(),
            field_type,
            is_required,
            ..FieldMetadata::default()
        })
        .collect()
    }

    fn validate(&self) -> Result<(), ValidationErrors> {
        let errors = self.validation_errors();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    fn default_values() -> Self {
        Self::new()
    }

    fn get_field_value(&self, field_name: &str) -> FieldValue {
        match field_name {
            LABEL_FIELD => self.label.clone().into(),
            ICON_FIELD => self.icon_id.clone().into(),
            COLOR_FIELD => self.color_override.clone().into(),
            DEFINITION_KIND_FIELD => self.definition_kind.as_str().to_owned().into(),
            COMBINATION_KEY_FIELD => self.combination_key.clone().into(),
            COMBINATION_MODIFIER_FIELD => self.combination_modifier.as_str().to_owned().into(),
            TEXT_FIELD => self.text.clone().into(),
            SUBMIT_TEXT_FIELD => FieldValue::Boolean(self.submit_text),
            _ => FieldValue::Null,
        }
    }

    fn set_field_value(&mut self, field_name: &str, value: FieldValue) {
        match (field_name, value) {
            (LABEL_FIELD, FieldValue::String(value)) => self.label = value,
            (ICON_FIELD, FieldValue::String(value)) => self.icon_id = value,
            (COLOR_FIELD, FieldValue::String(value)) => self.color_override = value,
            (DEFINITION_KIND_FIELD, FieldValue::String(value)) => {
                if let Some(kind) = ActionDefinitionKind::parse(&value) {
                    self.definition_kind = kind;
                }
            }
            (COMBINATION_KEY_FIELD, FieldValue::String(value)) => self.combination_key = value,
            (COMBINATION_MODIFIER_FIELD, FieldValue::String(value)) => {
                if let Some(modifier) = ActionFormCombinationModifier::parse(&value) {
                    self.combination_modifier = modifier;
                }
            }
            (TEXT_FIELD, FieldValue::String(value)) => self.text = value,
            (SUBMIT_TEXT_FIELD, FieldValue::Boolean(value)) => self.submit_text = value,
            _ => {}
        }
    }
}

pub(super) struct ActionFormSetup {
    pub(super) values: ActionFormValues,
    pub(super) preserved_definition: Option<TerminalActionDefinition>,
}

impl ActionFormSetup {
    pub(super) fn new(
        initial: Option<TerminalActionConfiguration>,
        locale: mimux_i18n::Locale,
    ) -> Self {
        let Some(configuration) = initial else {
            return Self {
                values: ActionFormValues::new(),
                preserved_definition: None,
            };
        };

        let mut values = ActionFormValues {
            label: crate::views::terminal::terminal_actions::action_configuration_configured_label(
                locale,
                &configuration,
            )
            .unwrap_or_default(),
            icon_id: crate::views::terminal::terminal_actions::action_configuration_icon_id(
                &configuration,
            )
            .to_owned(),
            color_override: configuration
                .color_override()
                .map(|color| color.to_string())
                .unwrap_or_default(),
            ..ActionFormValues::new()
        };
        let preserved_definition = match configuration.definition() {
            definition @ TerminalActionDefinition::BuiltIn(_) => {
                values.definition_preserved = true;
                Some(definition.clone())
            }
            TerminalActionDefinition::Text(action) => {
                values.definition_kind = ActionDefinitionKind::Text;
                values.text = action.text().to_string();
                values.submit_text = action.submit();
                None
            }
            definition @ TerminalActionDefinition::KeyCombination(_) => {
                if let Some(combination) = editable_combination(definition) {
                    values.set_combination(combination);
                    None
                } else {
                    values.definition_preserved = true;
                    Some(definition.clone())
                }
            }
        };

        Self {
            values,
            preserved_definition,
        }
    }
}

pub(super) fn action_form_combination_field_values(
    combination: KeyCombination,
) -> HashMap<String, FieldValue> {
    HashMap::from([
        (
            COMBINATION_KEY_FIELD.to_owned(),
            combination.key().to_string().into(),
        ),
        (
            COMBINATION_MODIFIER_FIELD.to_owned(),
            ActionFormCombinationModifier::from(combination.modifier())
                .as_str()
                .into(),
        ),
    ])
}

fn editable_combination(definition: &TerminalActionDefinition) -> Option<KeyCombination> {
    let TerminalActionDefinition::KeyCombination(keypress) = definition else {
        return None;
    };
    let modifier = match keypress.modifier()? {
        TerminalKeyCombinationModifier::Control => KeyCombinationModifier::Control,
        TerminalKeyCombinationModifier::Alt => KeyCombinationModifier::Alt,
    };
    let mut characters = keypress.key().as_ref().chars();
    let key = characters.next()?;
    if characters.next().is_some() {
        return None;
    }
    KeyCombination::try_new(key, modifier).ok()
}

fn build_text_definition(
    text: &str,
    submit: bool,
) -> Result<TerminalActionDefinition, ActionConfigurationError> {
    let text = TerminalActionText::try_new(text.to_owned()).map_err(|error| match error {
        TerminalActionTextError::Empty => ActionConfigurationError::MissingText,
        TerminalActionTextError::TooLong => ActionConfigurationError::TextTooLong,
        TerminalActionTextError::ControlCharacter => ActionConfigurationError::InvalidText,
    })?;
    Ok(TerminalActionDefinition::Text(TerminalTextAction::new(
        text, submit,
    )))
}

fn build_keypress_definition(
    combination: Option<KeyCombination>,
) -> Result<TerminalActionDefinition, ActionConfigurationError> {
    let combination = combination.ok_or(ActionConfigurationError::MissingCombination)?;
    let key = TerminalKeyCombinationKey::try_new(combination.key().to_string())
        .map_err(|_| ActionConfigurationError::InvalidCombination)?;
    let modifier = match combination.modifier() {
        KeyCombinationModifier::Control => TerminalKeyCombinationModifier::Control,
        KeyCombinationModifier::Alt => TerminalKeyCombinationModifier::Alt,
    };
    let keypress = TerminalKeyCombination::try_new(key, Some(modifier))
        .map_err(|_| ActionConfigurationError::InvalidCombination)?;
    Ok(TerminalActionDefinition::KeyCombination(keypress))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_adapter_reads_and_writes_every_control() {
        let mut form = ActionFormValues::default_values();
        for (field, value) in [
            (LABEL_FIELD, FieldValue::from("Clear")),
            (ICON_FIELD, FieldValue::from("eraser")),
            (DEFINITION_KIND_FIELD, FieldValue::from("text")),
            (COMBINATION_KEY_FIELD, FieldValue::from("l")),
            (COMBINATION_MODIFIER_FIELD, FieldValue::from("alt")),
            (TEXT_FIELD, FieldValue::from("clear")),
            (SUBMIT_TEXT_FIELD, FieldValue::from(true)),
        ] {
            form.set_field_value(field, value.clone());
            assert_eq!(form.get_field_value(field), value);
        }
    }

    #[test]
    fn form_values_build_and_require_the_strict_shortcut() {
        let combination = KeyCombination::try_new('L', KeyCombinationModifier::Control).unwrap();
        let mut values = valid_action_form_values(ActionDefinitionKind::Shortcut);
        values.set_combination(combination);
        let configuration = values.configuration(None).unwrap();

        let keypress = match configuration.definition() {
            TerminalActionDefinition::KeyCombination(keypress) => Some(keypress),
            TerminalActionDefinition::Text(_) | TerminalActionDefinition::BuiltIn(_) => None,
        }
        .unwrap();
        assert_eq!(keypress.key().as_ref(), "l");
        assert_eq!(
            keypress.modifier(),
            Some(TerminalKeyCombinationModifier::Control)
        );

        values.combination_key.clear();
        assert_eq!(
            values.configuration(None),
            Err(ActionConfigurationError::MissingCombination)
        );
    }

    #[test]
    fn form_values_build_direct_text_with_optional_submit() {
        for submit in [false, true] {
            let mut values = valid_action_form_values(ActionDefinitionKind::Text);
            values.text = "git status --short".to_owned();
            values.submit_text = submit;
            let configuration = values.configuration(None).unwrap();
            let expected = TerminalActionDefinition::Text(TerminalTextAction::new(
                TerminalActionText::try_new("git status --short".to_owned()).unwrap(),
                submit,
            ));

            assert_eq!(configuration.definition(), &expected);
        }

        let mut values = valid_action_form_values(ActionDefinitionKind::Text);
        values.text.clear();
        assert_eq!(
            values.configuration(None),
            Err(ActionConfigurationError::MissingText)
        );
    }

    #[test]
    fn form_values_accept_an_icon_without_a_label() {
        let mut values = valid_action_form_values(ActionDefinitionKind::Text);
        values.label.clear();
        let configuration = values.configuration(None).unwrap();

        assert_eq!(configuration.label(), None);
        assert_eq!(
            configuration.icon().map_or("terminal", AsRef::as_ref),
            "terminal"
        );
    }

    #[test]
    fn form_labels_use_the_trimmed_length_and_the_constructor_error() {
        let mut values = valid_action_form_values(ActionDefinitionKind::Text);
        let label = "x".repeat(64);
        values.label = format!("  {label}  ");
        let configuration = values.configuration(None).unwrap();
        assert_eq!(
            configuration.label().map(AsRef::as_ref),
            Some(label.as_str())
        );
        for (label, expected) in [
            ("x".repeat(65), ActionConfigurationError::LabelTooLong),
            (
                format!("\0{}", " ".repeat(64)),
                ActionConfigurationError::InvalidLabel,
            ),
        ] {
            values.label = label;
            assert_eq!(values.configuration(None), Err(expected));
        }
    }

    #[test]
    fn existing_strict_shortcuts_are_editable() {
        let definition = build_keypress_definition(Some(
            KeyCombination::try_new('G', KeyCombinationModifier::Control).unwrap(),
        ))
        .unwrap();

        assert_eq!(
            editable_combination(&definition),
            Some(KeyCombination::try_new('G', KeyCombinationModifier::Control).unwrap())
        );
    }

    #[test]
    fn unsupported_definitions_are_preserved_while_editing_metadata() {
        let definition = TerminalActionDefinition::KeyCombination(
            TerminalKeyCombination::try_new(
                TerminalKeyCombinationKey::try_new("|".to_owned()).unwrap(),
                None,
            )
            .unwrap(),
        );

        let initial = TerminalActionConfiguration::new(
            Some(TerminalActionLabel::try_new("Pipe input".to_owned()).unwrap()),
            TerminalActionIcon::try_new("split".to_owned()).unwrap(),
            definition.clone(),
        );
        let setup = ActionFormSetup::new(Some(initial), mimux_i18n::Locale::en);
        let configuration = setup
            .values
            .configuration(setup.preserved_definition.as_ref())
            .unwrap();

        assert_eq!(configuration.definition(), &definition);
        assert_eq!(editable_combination(&definition), None);
    }

    #[test]
    fn existing_text_actions_are_editable_with_their_submit_choice() {
        let configuration = TerminalActionConfiguration::new(
            Some(TerminalActionLabel::try_new("Git status".to_owned()).unwrap()),
            TerminalActionIcon::try_new("terminal".to_owned()).unwrap(),
            TerminalActionDefinition::Text(TerminalTextAction::new(
                TerminalActionText::try_new("git status".to_owned()).unwrap(),
                true,
            )),
        );

        let setup = ActionFormSetup::new(Some(configuration), mimux_i18n::Locale::en);

        assert_eq!(setup.values.definition_kind, ActionDefinitionKind::Text);
        assert_eq!(setup.values.text, "git status");
        assert!(setup.values.submit_text);
        assert!(setup.preserved_definition.is_none());
    }

    fn valid_action_form_values(definition_kind: ActionDefinitionKind) -> ActionFormValues {
        ActionFormValues {
            label: "Clear".to_owned(),
            definition_kind,
            text: "hx".to_owned(),
            ..ActionFormValues::new()
        }
    }
}
