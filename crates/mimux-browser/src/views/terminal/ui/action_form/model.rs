use mimux_models::{
    TerminalActionAppearance, TerminalActionConfiguration, TerminalActionDefinition,
    TerminalActionIcon, TerminalActionLabel, TerminalActionLabelError, TerminalActionText,
    TerminalActionTextError, TerminalKeyCombination, TerminalKeyCombinationModifier,
    TerminalTextAction, rgb_color::RgbColor,
};

use crate::shared::{field_errors::FieldErrors, ui::key_combination_picker::KeyCombination};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ActionFormField {
    Label,
    Icon,
    Color,
    DefinitionKind,
    CombinationKey,
    Text,
}

pub(super) type ActionFormErrors = FieldErrors<ActionFormField, ActionConfigurationError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ActionDefinitionKind {
    Shortcut,
    Text,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ActionConfigurationError {
    InvalidLabel,
    LabelTooLong,
    InvalidIcon,
    InvalidColor,
    MissingCombination,
    MissingText,
    InvalidText,
    TextTooLong,
    MissingPreservedDefinition,
}

impl ActionConfigurationError {
    const fn field(self) -> ActionFormField {
        match self {
            Self::InvalidLabel | Self::LabelTooLong => ActionFormField::Label,
            Self::InvalidIcon => ActionFormField::Icon,
            Self::InvalidColor => ActionFormField::Color,
            Self::MissingCombination => ActionFormField::CombinationKey,
            Self::MissingText | Self::InvalidText | Self::TextTooLong => ActionFormField::Text,
            Self::MissingPreservedDefinition => ActionFormField::DefinitionKind,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ActionFormValues {
    label: String,
    icon_id: String,
    color_override: String,
    definition_kind: ActionDefinitionKind,
    combination_key: String,
    combination_modifier: String,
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
            combination_modifier: String::new(),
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
        let key = self.combination_key.parse().ok()?;
        let modifier = match self.combination_modifier.as_str() {
            "" => None,
            modifier => Some(modifier.parse().ok()?),
        };
        let combination = TerminalKeyCombination::try_new(key, modifier).ok()?;
        KeyCombination::try_new(combination).ok()
    }

    pub(super) fn text_input(&self) -> &str {
        &self.text
    }

    pub(super) const fn submit_text(&self) -> bool {
        self.submit_text
    }

    pub(super) fn set_label(&mut self, label: String) {
        self.label = label;
    }

    pub(super) fn set_icon_id(&mut self, icon_id: String) {
        self.icon_id = icon_id;
    }

    pub(super) fn set_color_override(&mut self, color_override: String) {
        self.color_override = color_override;
    }

    pub(super) const fn set_definition_kind(&mut self, definition_kind: ActionDefinitionKind) {
        self.definition_kind = definition_kind;
    }

    pub(super) fn set_text(&mut self, text: String) {
        self.text = text;
    }

    pub(super) const fn set_submit_text(&mut self, submit_text: bool) {
        self.submit_text = submit_text;
    }

    pub(super) fn set_combination(&mut self, combination: KeyCombination) {
        let combination = combination.terminal_combination();
        self.combination_key = combination.key().to_string();
        combination_modifier_input(combination.modifier())
            .clone_into(&mut self.combination_modifier);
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

    pub(super) fn validation_errors(&self) -> ActionFormErrors {
        let mut errors = FieldErrors::new();
        for error in [
            self.validated_label().map(|_| ()),
            self.validated_icon().map(|_| ()),
            self.validated_color().map(|_| ()),
            self.validated_definition().map(|_| ()),
        ]
        .into_iter()
        .filter_map(Result::err)
        {
            errors.add(error.field(), error);
        }
        errors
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

fn combination_modifier_input(modifier: Option<TerminalKeyCombinationModifier>) -> &'static str {
    modifier.map_or("", TerminalKeyCombinationModifier::as_str)
}

fn editable_combination(definition: &TerminalActionDefinition) -> Option<KeyCombination> {
    let TerminalActionDefinition::KeyCombination(keypress) = definition else {
        return None;
    };
    KeyCombination::try_new(*keypress).ok()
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
    Ok(TerminalActionDefinition::KeyCombination(
        combination.terminal_combination(),
    ))
}

#[cfg(test)]
mod tests {
    use mimux_models::TerminalKeyCombinationKey;

    use super::*;

    #[test]
    fn form_values_build_and_require_the_strict_shortcut() {
        let combination = key_combination("l", Some(TerminalKeyCombinationModifier::Control));
        let mut values = valid_action_form_values(ActionDefinitionKind::Shortcut);
        values.set_combination(combination);
        let configuration = values.configuration(None).unwrap();

        let keypress = match configuration.definition() {
            TerminalActionDefinition::KeyCombination(keypress) => Some(keypress),
            TerminalActionDefinition::Text(_) | TerminalActionDefinition::BuiltIn(_) => None,
        }
        .unwrap();
        assert_eq!(keypress.key().to_string(), "l");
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
        for combination in [
            key_combination("g", Some(TerminalKeyCombinationModifier::Control)),
            key_combination("end", Some(TerminalKeyCombinationModifier::Control)),
            key_combination("f5", None),
        ] {
            let definition = build_keypress_definition(Some(combination)).unwrap();

            assert_eq!(editable_combination(&definition), Some(combination));
        }
    }

    #[test]
    fn form_values_keep_named_keys_and_absent_modifiers() {
        let mut values = valid_action_form_values(ActionDefinitionKind::Shortcut);
        for combination in [
            key_combination("page_down", None),
            key_combination("end", Some(TerminalKeyCombinationModifier::Control)),
        ] {
            values.set_combination(combination);

            assert_eq!(values.combination(), Some(combination));
        }
    }

    #[test]
    fn unsupported_definitions_are_preserved_while_editing_metadata() {
        let definition = TerminalActionDefinition::KeyCombination(
            TerminalKeyCombination::try_new(
                "|".parse::<TerminalKeyCombinationKey>().unwrap(),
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

    fn key_combination(
        key: &str,
        modifier: Option<TerminalKeyCombinationModifier>,
    ) -> KeyCombination {
        KeyCombination::try_new(
            TerminalKeyCombination::try_new(key.parse().unwrap(), modifier).unwrap(),
        )
        .unwrap()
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
