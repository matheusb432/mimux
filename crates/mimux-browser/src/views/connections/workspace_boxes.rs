//! The boxes this app can call, each a gateway to the same workspace: the box that served the
//! page, and the others the workspace reports. The app keeps them in its own storage so it can
//! reach another box while the one that told it about them is off.

use std::{fmt, str::FromStr};

use mimux_models::{
    MachineName,
    connections::{ConnectionOrigin, WorkspaceGateway},
};

use crate::shared::browser_storage::{BrowserStorageKey, local_storage};

const WORKSPACE_BOXES_STORAGE_KEY: BrowserStorageKey<StoredBoxes> =
    BrowserStorageKey::new("mimux.boxes.v1");
/// Computers added by hand before the app learned boxes from the workspace, which it still tries
/// until the workspace says whether they belong to it.
const LEGACY_COMPUTERS_STORAGE_KEY: BrowserStorageKey<StoredOrigins> =
    BrowserStorageKey::new("mimux.computers");
/// The box the app called last, which it calls first at the next launch.
const LAST_GATEWAY_STORAGE_KEY: BrowserStorageKey<StoredOrigin> =
    BrowserStorageKey::new("mimux.gateway");
/// Bounds what a damaged or hostile workspace answer can make the app keep and check.
const WORKSPACE_BOXES_MAX: usize = 8;

/// What the app last learned about one box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BoxReachability {
    #[default]
    Unchecked,
    Checking,
    Answering,
    /// It answers without recognizing this app.
    Unpaired,
    /// It recognizes this app but holds it locked until it unlocks there.
    Locked,
    Silent,
}

impl BoxReachability {
    /// Names the reachability for styles and browser tests, independent of the displayed copy.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Unchecked => "unchecked",
            Self::Checking => "checking",
            Self::Answering => "answering",
            Self::Unpaired => "unpaired",
            Self::Locked => "locked",
            Self::Silent => "silent",
        }
    }
}

/// A box the app can call, named by its machine name once it named itself.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct WorkspaceBox {
    pub(crate) origin: ConnectionOrigin,
    pub(crate) machine: Option<MachineName>,
}

impl WorkspaceBox {
    /// Names the box by its machine name, or before it named itself, by the first label of its
    /// DNS name or its address.
    pub(crate) fn name(&self) -> String {
        self.machine.as_ref().map_or_else(
            || {
                self.origin
                    .domain()
                    .and_then(|domain| domain.split('.').next())
                    .unwrap_or_else(|| self.origin.authority())
                    .to_owned()
            },
            ToString::to_string,
        )
    }
}

/// The page's box, then the other boxes in the order the app learned them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct WorkspaceBoxes {
    boxes: Vec<WorkspaceBox>,
}

impl WorkspaceBoxes {
    /// Starts from the boxes `stored` names, or the computers added by hand before, always with
    /// the page's box first, named as `stored` names it.
    pub(crate) fn new(
        page: ConnectionOrigin,
        stored: Vec<WorkspaceBox>,
        legacy: Vec<ConnectionOrigin>,
    ) -> Self {
        let machine = stored
            .iter()
            .find(|known| known.origin == page)
            .and_then(|known| known.machine.clone());
        let mut boxes = Self {
            boxes: vec![WorkspaceBox {
                origin: page,
                machine,
            }],
        };
        let known = if stored.is_empty() {
            legacy
                .into_iter()
                .map(|origin| WorkspaceBox {
                    origin,
                    machine: None,
                })
                .collect()
        } else {
            stored
        };
        for known in known {
            boxes.insert(known);
        }
        boxes
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &WorkspaceBox> {
        self.boxes.iter()
    }

    pub(crate) fn page(&self) -> &WorkspaceBox {
        &self.boxes[0]
    }

    pub(crate) fn get(&self, origin: &ConnectionOrigin) -> Option<&WorkspaceBox> {
        self.boxes.iter().find(|known| known.origin == *origin)
    }

    /// Whether the app knows a box besides the page's.
    pub(crate) fn has_others(&self) -> bool {
        self.boxes.len() > 1
    }

    /// Records the machine name the box at `origin` answered with; a box another origin held
    /// that name for moved there, so the app forgets the old origin.
    pub(crate) fn name_box(&mut self, origin: &ConnectionOrigin, machine: &MachineName) {
        let Some(index) = self.boxes.iter().position(|known| known.origin == *origin) else {
            return;
        };
        self.boxes[index].machine = Some(machine.clone());
        let page = self.boxes[0].origin.clone();
        self.boxes.retain(|known| {
            known.origin == *origin
                || known.origin == page
                || known.machine.as_ref() != Some(machine)
        });
    }

    /// Learns the workspace the box at `gateway` serves: its machine name and its peers, which
    /// become boxes the app calls where they announced an origin. A box that named itself and is
    /// neither the gateway nor one of its peers left the workspace, so the app forgets it, except
    /// the page's box.
    pub(crate) fn learn_workspace(
        &mut self,
        gateway: &ConnectionOrigin,
        machine: &MachineName,
        peers: &[WorkspaceGateway],
    ) {
        self.name_box(gateway, machine);
        for peer in peers {
            let Some(origin) = &peer.origin else {
                continue;
            };
            let origin = origin.as_origin();
            if self.get(origin).is_none() {
                self.insert(WorkspaceBox {
                    origin: origin.clone(),
                    machine: None,
                });
            }
            self.name_box(origin, &peer.machine);
        }
        let page = self.boxes[0].origin.clone();
        self.boxes.retain(|known| {
            known.origin == page
                || known.machine.as_ref().is_none_or(|known| {
                    known == machine || peers.iter().any(|peer| peer.machine == *known)
                })
        });
    }

    fn insert(&mut self, known: WorkspaceBox) {
        if self.get(&known.origin).is_some() || self.boxes.len() == WORKSPACE_BOXES_MAX {
            return;
        }
        self.boxes.push(known);
    }

    /// Reads the boxes this page's app keeps, starting from `page`.
    pub(crate) fn load(page: ConnectionOrigin) -> Self {
        let storage = local_storage();
        let stored = storage
            .as_ref()
            .and_then(|storage| WORKSPACE_BOXES_STORAGE_KEY.read(storage).ok().flatten())
            .map_or_default(|stored| stored.0);
        let legacy = storage
            .as_ref()
            .and_then(|storage| LEGACY_COMPUTERS_STORAGE_KEY.read(storage).ok().flatten())
            .map_or_default(|legacy| legacy.0);
        Self::new(page, stored, legacy)
    }

    /// Keeps the boxes for the next launch, which a full or refused storage only costs the app
    /// what it learned since.
    pub(crate) fn save(&self) {
        if let Some(storage) = local_storage() {
            let _ = WORKSPACE_BOXES_STORAGE_KEY.write(&storage, &StoredBoxes(self.boxes.clone()));
        }
    }
}

/// The box the app called last, when it still knows it.
pub(crate) fn last_gateway(boxes: &WorkspaceBoxes) -> ConnectionOrigin {
    local_storage()
        .and_then(|storage| LAST_GATEWAY_STORAGE_KEY.read(&storage).ok().flatten())
        .map(|stored| stored.0)
        .filter(|origin| boxes.get(origin).is_some())
        .unwrap_or_else(|| boxes.page().origin.clone())
}

pub(crate) fn remember_last_gateway(origin: &ConnectionOrigin) {
    if let Some(storage) = local_storage() {
        let _ = LAST_GATEWAY_STORAGE_KEY.write(&storage, &StoredOrigin(origin.clone()));
    }
}

/// One box per line: its origin, then its machine name once known.
struct StoredBoxes(Vec<WorkspaceBox>);

impl FromStr for StoredBoxes {
    type Err = !;

    /// Repairs stored text by skipping invalid lines.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self(
            value
                .lines()
                .filter_map(|line| {
                    let (origin, machine) = line
                        .split_once(' ')
                        .map_or((line, None), |(origin, machine)| (origin, Some(machine)));
                    Some(WorkspaceBox {
                        origin: ConnectionOrigin::parse(origin).ok()?,
                        machine: match machine {
                            Some(machine) => Some(machine.parse().ok()?),
                            None => None,
                        },
                    })
                })
                .take(WORKSPACE_BOXES_MAX)
                .collect(),
        ))
    }
}

impl fmt::Display for StoredBoxes {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, known) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str("\n")?;
            }
            formatter.write_str(known.origin.as_str())?;
            if let Some(machine) = &known.machine {
                write!(formatter, " {machine}")?;
            }
        }
        Ok(())
    }
}

/// Origins, one per line, as the app kept the computers added by hand.
struct StoredOrigins(Vec<ConnectionOrigin>);

impl FromStr for StoredOrigins {
    type Err = !;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self(
            value
                .lines()
                .filter_map(|line| ConnectionOrigin::parse(line).ok())
                .take(WORKSPACE_BOXES_MAX)
                .collect(),
        ))
    }
}

impl fmt::Display for StoredOrigins {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, origin) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str("\n")?;
            }
            formatter.write_str(origin.as_str())?;
        }
        Ok(())
    }
}

struct StoredOrigin(ConnectionOrigin);

impl FromStr for StoredOrigin {
    type Err = mimux_models::connections::ConnectionValueError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        ConnectionOrigin::parse(value).map(Self)
    }
}

impl fmt::Display for StoredOrigin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0.as_str())
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::HttpsConnectionOrigin;

    use super::*;

    fn origin(name: &str) -> ConnectionOrigin {
        ConnectionOrigin::parse(&format!("https://{name}.example.ts.net")).unwrap()
    }

    fn machine(name: &str) -> MachineName {
        MachineName::try_new(name.to_owned()).unwrap()
    }

    fn peer(name: &str, host: Option<&str>) -> WorkspaceGateway {
        WorkspaceGateway {
            machine: machine(name),
            origin: host.map(|host| HttpsConnectionOrigin::try_from(origin(host)).unwrap()),
            wake: mimux_models::RemoteHostWake::default(),
        }
    }

    fn names(boxes: &WorkspaceBoxes) -> Vec<(String, String)> {
        boxes
            .iter()
            .map(|known| (known.origin.as_str().to_owned(), known.name()))
            .collect()
    }

    #[test]
    fn the_page_box_comes_first_and_hand_added_computers_seed_a_new_list() {
        let boxes = WorkspaceBoxes::new(
            origin("desk"),
            Vec::new(),
            vec![origin("notebook"), origin("desk")],
        );
        assert_eq!(
            names(&boxes),
            [
                (origin("desk").as_str().to_owned(), "desk".to_owned()),
                (
                    origin("notebook").as_str().to_owned(),
                    "notebook".to_owned()
                ),
            ]
        );
        assert!(boxes.has_others());
    }

    #[test]
    fn the_page_box_keeps_the_name_it_was_stored_with() {
        let boxes = WorkspaceBoxes::new(
            origin("desk"),
            vec![
                WorkspaceBox {
                    origin: origin("notebook"),
                    machine: Some(machine("gus")),
                },
                WorkspaceBox {
                    origin: origin("desk"),
                    machine: Some(machine("tower")),
                },
            ],
            Vec::new(),
        );
        assert_eq!(
            names(&boxes),
            [
                (origin("desk").as_str().to_owned(), "tower".to_owned()),
                (origin("notebook").as_str().to_owned(), "gus".to_owned()),
            ]
        );
    }

    #[test]
    fn a_workspace_answer_names_boxes_adds_announced_peers_and_drops_boxes_that_left() {
        let mut boxes = WorkspaceBoxes::new(
            origin("desk"),
            Vec::new(),
            vec![origin("notebook"), origin("old-rig")],
        );
        boxes.name_box(&origin("old-rig"), &machine("rig"));
        boxes.learn_workspace(
            &origin("desk"),
            &machine("tower"),
            &[peer("gus", Some("notebook")), peer("spare", None)],
        );
        assert_eq!(
            names(&boxes),
            [
                (origin("desk").as_str().to_owned(), "tower".to_owned()),
                (origin("notebook").as_str().to_owned(), "gus".to_owned()),
            ],
            "rig named itself outside the workspace, and spare announced no origin yet"
        );
    }

    #[test]
    fn a_peer_without_an_announced_origin_keeps_the_one_the_app_knows() {
        let mut boxes = WorkspaceBoxes::new(
            origin("desk"),
            vec![WorkspaceBox {
                origin: origin("notebook"),
                machine: Some(machine("gus")),
            }],
            Vec::new(),
        );
        boxes.learn_workspace(&origin("desk"), &machine("tower"), &[peer("gus", None)]);
        assert_eq!(boxes.iter().count(), 2);
        boxes.learn_workspace(
            &origin("desk"),
            &machine("tower"),
            &[peer("gus", Some("gus-renamed"))],
        );
        assert_eq!(
            names(&boxes),
            [
                (origin("desk").as_str().to_owned(), "tower".to_owned()),
                (origin("gus-renamed").as_str().to_owned(), "gus".to_owned()),
            ],
            "a box announcing another origin moved there"
        );
    }

    #[test]
    fn a_workspace_of_one_box_drops_the_others_but_never_the_page_box() {
        let mut boxes = WorkspaceBoxes::new(
            origin("desk"),
            vec![WorkspaceBox {
                origin: origin("notebook"),
                machine: Some(machine("gus")),
            }],
            Vec::new(),
        );
        boxes.learn_workspace(&origin("notebook"), &machine("gus"), &[]);
        assert_eq!(boxes.iter().count(), 2, "the page's box stays");
        boxes.learn_workspace(&origin("desk"), &machine("tower"), &[]);
        assert_eq!(boxes.iter().count(), 1);
    }

    #[test]
    fn saved_http_addresses_cannot_route_calls_to_another_machine() {
        let remote = "http://192.0.2.8:7682";
        let page = "http://127.0.0.1:7681";
        let peer = origin("notebook");
        let saved = format!("{remote}\n{page}\n{}", peer.as_str());
        let Ok(boxes) = saved.parse::<StoredBoxes>();
        let Ok(legacy) = saved.parse::<StoredOrigins>();
        let expected = format!("{page}\n{}", peer.as_str());
        assert_eq!(boxes.to_string(), expected);
        assert_eq!(legacy.to_string(), expected);
        assert!(remote.parse::<StoredOrigin>().is_err());
    }

    #[test]
    fn stored_boxes_round_trip_and_skip_invalid_lines() {
        let stored = format!(
            "{} tower\nnot an origin\n{} bad:name\n{}",
            origin("desk").as_str(),
            origin("rig").as_str(),
            origin("notebook").as_str()
        );
        let Ok(read) = stored.parse::<StoredBoxes>();
        assert_eq!(read.0.len(), 2);
        assert_eq!(
            read.to_string(),
            format!(
                "{} tower\n{}",
                origin("desk").as_str(),
                origin("notebook").as_str()
            )
        );
    }
}
