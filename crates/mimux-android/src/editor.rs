use std::{cell::RefCell, fs, rc::Rc};

use mimux_models::{
    RemoteHostWakeTarget,
    connections::HttpsConnectionOrigin,
    phone_computer_list::{
        PhoneComputer, PhoneComputerKind, PhoneComputerList, PhoneComputerName, ProbeAddress,
        ProbeAddresses,
    },
};
use mimux_wire::phone_computer_list::{phone_computer_list_from_toml, phone_computer_list_to_toml};
use slint::{ComponentHandle as _, SharedString};

use crate::{
    AppWindow, ComputerListFile, Screen,
    screens::{ComputerForm, EditorProblem, ImportReview},
};

struct Editor {
    original: PhoneComputerList,
    selected: Option<PhoneComputerName>,
    import: Option<PhoneComputerList>,
}

impl ComputerListFile {
    pub fn connect_editor(window: &AppWindow, file: Option<Self>, on_saved: impl Fn() + 'static) {
        let state = Rc::new(RefCell::new(None::<Editor>));
        let opening = state.clone();
        let source = file.clone();
        let weak = window.as_weak();
        window.on_edit_requested(move |name| {
            let Some(window) = weak.upgrade() else { return };
            window.set_review(ImportReview::default());
            window.set_editing(!name.is_empty());
            window.set_form(ComputerForm::default());
            window.invoke_show(Screen::Editor);
            let result = Editor::open(source.as_ref(), &name);
            let (editor, problem) = match result {
                Ok((editor, form)) => {
                    window.set_form(form);
                    (Some(editor), EditorProblem::None)
                }
                Err(problem) => (None, problem),
            };
            opening.replace(editor);
            window.set_problem(problem);
        });
        let scanning = state.clone();
        let weak = window.as_weak();
        window.on_scanned(move |text| {
            let Some(window) = weak.upgrade() else { return };
            if window.get_screen() != Screen::Editor || window.get_editing() {
                return;
            }
            let mut state = scanning.borrow_mut();
            let Some(editor) = state.as_mut() else { return };
            match editor.review(&text) {
                Ok(review) => {
                    window.set_problem(EditorProblem::None);
                    window.set_review(review);
                }
                Err(problem) => window.set_problem(problem),
            }
        });
        let weak = window.as_weak();
        window.on_save_requested(move |remove| {
            let (Some(window), Some(file)) = (weak.upgrade(), &file) else {
                return;
            };
            let state = state.borrow();
            let Some(editor) = state.as_ref() else { return };
            match editor.save(file, &window.get_form(), remove) {
                Ok(()) => {
                    on_saved();
                    window.invoke_show(Screen::Home);
                }
                Err(problem) => window.set_problem(problem),
            }
        });
    }

    fn load_for_edit(&self) -> Result<PhoneComputerList, EditorProblem> {
        self.load().map(Option::unwrap_or_default).map_err(|error| {
            log::warn!("cannot edit computers: {error}");
            EditorProblem::Read
        })
    }

    fn save(&self, list: &PhoneComputerList) -> Result<(), EditorProblem> {
        let text = phone_computer_list_to_toml(list).map_err(|error| {
            log::error!("cannot encode computers: {error}");
            EditorProblem::Write
        })?;
        // USB updates leave lists managed on the phone in place.
        let text = format!("# Managed by Mimux for Android.\n{text}");
        let temporary = self.path().with_extension("tmp");
        fs::write(&temporary, text)
            .and_then(|()| fs::rename(temporary, self.path()))
            .map_err(|error| {
                log::warn!("cannot write computers: {error}");
                EditorProblem::Write
            })
    }
}

impl Editor {
    fn open(
        file: Option<&ComputerListFile>,
        name: &str,
    ) -> Result<(Self, ComputerForm), EditorProblem> {
        let original = file.ok_or(EditorProblem::Read)?.load_for_edit()?;
        let selected = PhoneComputerName::new(name);
        let mut form = match &selected {
            Some(name) => ComputerForm::from(original.get(name).ok_or(EditorProblem::Changed)?),
            None => ComputerForm::default(),
        };
        form.origins = original
            .page_origins()
            .unwrap_or_default()
            .iter()
            .map(HttpsConnectionOrigin::as_str)
            .collect::<Vec<_>>()
            .join(", ")
            .into();
        Ok((
            Self {
                original,
                selected,
                import: None,
            },
            form,
        ))
    }

    fn review(&mut self, text: &str) -> Result<ImportReview, EditorProblem> {
        let incoming =
            phone_computer_list_from_toml(text).map_err(|_| EditorProblem::InvalidCode)?;
        if incoming.computers().is_empty() {
            return Err(EditorProblem::InvalidCode);
        }
        let review = ImportReview {
            computers: incoming
                .computers()
                .iter()
                .map(ComputerForm::from)
                .collect::<Vec<_>>()
                .as_slice()
                .into(),
            origins: incoming
                .page_origins()
                .unwrap_or_default()
                .iter()
                .map(|origin| SharedString::from(origin.as_str()))
                .collect::<Vec<_>>()
                .as_slice()
                .into(),
        };
        self.import = Some(incoming);
        Ok(review)
    }

    fn save(
        &self,
        file: &ComputerListFile,
        form: &ComputerForm,
        remove: bool,
    ) -> Result<(), EditorProblem> {
        if file.load_for_edit()? != self.original {
            return Err(EditorProblem::Changed);
        }
        let mut computers = self.original.computers().to_vec();
        let mut origins = self.original.page_origins().map(<[_]>::to_vec);
        if let Some(incoming) = &self.import {
            merge_import(&mut computers, &mut origins, incoming);
        } else if remove {
            computers.retain(|computer| Some(&computer.name) != self.selected.as_ref());
        } else {
            let computer = PhoneComputer::try_from(form)?;
            match computers
                .iter_mut()
                .find(|computer| Some(&computer.name) == self.selected.as_ref())
            {
                Some(existing) => *existing = computer,
                None => computers.push(computer),
            }
            if !form.origins.trim().is_empty() || origins.is_some() {
                origins = Some(
                    entries(&form.origins)
                        .map(HttpsConnectionOrigin::try_new)
                        .collect::<Result<_, _>>()
                        .map_err(|_| EditorProblem::Origins)?,
                );
            }
        }
        let mut list =
            PhoneComputerList::try_new(computers).map_err(|_| EditorProblem::Duplicate)?;
        if let Some(origins) = origins {
            list = list.with_page_origins(origins);
        }
        file.save(&list)
    }
}

fn merge_import(
    computers: &mut Vec<PhoneComputer>,
    origins: &mut Option<Vec<HttpsConnectionOrigin>>,
    incoming: &PhoneComputerList,
) {
    for new in incoming.computers() {
        if let Some(existing) = computers
            .iter_mut()
            .find(|computer| computer.name == new.name)
        {
            *existing = PhoneComputer {
                kind: existing.kind,
                ..new.clone()
            };
        } else {
            computers.push(new.clone());
        }
    }
    if let Some(additions) = incoming.page_origins() {
        let trusted = origins.get_or_insert_default();
        for origin in additions {
            if !trusted.contains(origin) {
                trusted.push(origin.clone());
            }
        }
    }
}

fn entries(text: &str) -> impl Iterator<Item = &str> {
    text.split(',').map(str::trim).filter(|s| !s.is_empty())
}

impl TryFrom<&ComputerForm> for PhoneComputer {
    type Error = EditorProblem;

    fn try_from(form: &ComputerForm) -> Result<Self, Self::Error> {
        Ok(Self {
            name: PhoneComputerName::new(&form.name).ok_or(EditorProblem::Name)?,
            kind: if form.laptop {
                PhoneComputerKind::Laptop
            } else {
                PhoneComputerKind::Desktop
            },
            wake: RemoteHostWakeTarget {
                mac: form.mac.trim().parse().map_err(|_| EditorProblem::Mac)?,
                home_gateway_mac: form
                    .gateway
                    .trim()
                    .parse()
                    .map_err(|_| EditorProblem::Gateway)?,
            },
            addresses: entries(&form.addresses)
                .map(ProbeAddress::new)
                .collect::<Option<Vec<_>>>()
                .and_then(ProbeAddresses::new)
                .ok_or(EditorProblem::Addresses)?,
        })
    }
}

impl From<&PhoneComputer> for ComputerForm {
    fn from(computer: &PhoneComputer) -> Self {
        Self {
            name: computer.name.as_str().into(),
            laptop: computer.kind == PhoneComputerKind::Laptop,
            mac: computer.wake.mac.to_string().into(),
            gateway: computer.wake.home_gateway_mac.to_string().into(),
            addresses: computer
                .addresses
                .as_slice()
                .iter()
                .map(ProbeAddress::as_str)
                .collect::<Vec<_>>()
                .join(", ")
                .into(),
            origins: SharedString::default(),
        }
    }
}
