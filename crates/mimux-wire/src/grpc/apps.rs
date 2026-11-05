use mimux_models::{
    ProjectId,
    agents::AgentTime,
    apps::{
        AppId, AppLink,
        items::{
            AppFeed, AppFeedState, AppIcon, AppIconFormat, AppItem, AppItemCountLabel,
            AppItemCounts, AppItemDetail, AppItemId, AppItemNoun, AppItemState, AppItemTitle,
            AppItems, AppItemsSummary,
        },
    },
};

use crate::{grpc::DecodeModelError, pb};

impl From<&AppIcon> for pb::AppIcon {
    fn from(icon: &AppIcon) -> Self {
        Self {
            format: match icon.format() {
                AppIconFormat::Png => pb::AppIconFormat::Png,
                AppIconFormat::Svg => pb::AppIconFormat::Svg,
            }
            .into(),
            data: icon.bytes().to_vec(),
        }
    }
}

impl From<AppFeedState> for pb::AppItemsFeedState {
    fn from(state: AppFeedState) -> Self {
        match state {
            AppFeedState::Connecting => Self::Connecting,
            AppFeedState::Following => Self::Following,
            AppFeedState::Unreachable => Self::Unreachable,
        }
    }
}

impl From<&AppItemCountLabel> for pb::AppItemCountLabel {
    fn from(label: &AppItemCountLabel) -> Self {
        Self {
            one: label.one.as_ref().to_owned(),
            other: label.other.as_ref().to_owned(),
        }
    }
}

impl From<&AppItem> for pb::AppItem {
    fn from(item: &AppItem) -> Self {
        Self {
            id: item.id.as_ref().to_owned(),
            title: item.title.as_ref().to_owned(),
            detail: item.detail.as_ref().to_owned(),
            state: match item.state {
                AppItemState::NeedsYou => pb::AppItemState::NeedsYou,
                AppItemState::Working => pb::AppItemState::Working,
                AppItemState::Done => pb::AppItemState::Done,
            }
            .into(),
            since_unix_micros: item.since.map(AgentTime::unix_micros),
            link: item.link.as_ref().to_owned(),
            project_id: item.project.as_ref().map(ToString::to_string),
        }
    }
}

impl From<&AppFeed> for pb::AppItems {
    fn from(feed: &AppFeed) -> Self {
        Self {
            app_id: feed.app.to_string(),
            state: pb::AppItemsFeedState::from(feed.state).into(),
            icon: feed.icon.as_ref().map(Into::into),
            count_label: feed.items.count_label().map(Into::into),
            items: feed.items.as_slice().iter().map(Into::into).collect(),
        }
    }
}

impl From<&AppFeed> for pb::AppItemsSummary {
    fn from(feed: &AppFeed) -> Self {
        Self::from(&AppItemsSummary::new(feed))
    }
}

impl From<&AppItemsSummary> for pb::AppItemsSummary {
    fn from(summary: &AppItemsSummary) -> Self {
        let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
        Self {
            app_id: summary.app.to_string(),
            state: pb::AppItemsFeedState::from(summary.state).into(),
            count_label: summary.count_label.as_ref().map(Into::into),
            needs_you: count(summary.counts.needs_you),
            working: count(summary.counts.working),
            done: count(summary.counts.done),
        }
    }
}

impl TryFrom<pb::AppItemsFeedState> for AppFeedState {
    type Error = DecodeModelError;

    fn try_from(state: pb::AppItemsFeedState) -> Result<Self, Self::Error> {
        match state {
            pb::AppItemsFeedState::Connecting => Ok(Self::Connecting),
            pb::AppItemsFeedState::Following => Ok(Self::Following),
            pb::AppItemsFeedState::Unreachable => Ok(Self::Unreachable),
            pb::AppItemsFeedState::Unspecified => Err(DecodeModelError::UnknownEnum("state")),
        }
    }
}

impl TryFrom<pb::AppItemCountLabel> for AppItemCountLabel {
    type Error = DecodeModelError;

    fn try_from(label: pb::AppItemCountLabel) -> Result<Self, Self::Error> {
        let noun = |noun| AppItemNoun::try_new(noun).map_err(|_| invalid("count_label"));
        Ok(Self {
            one: noun(label.one)?,
            other: noun(label.other)?,
        })
    }
}

impl TryFrom<pb::AppIcon> for AppIcon {
    type Error = DecodeModelError;

    fn try_from(icon: pb::AppIcon) -> Result<Self, Self::Error> {
        let format = match icon.format() {
            pb::AppIconFormat::Png => AppIconFormat::Png,
            pb::AppIconFormat::Svg => AppIconFormat::Svg,
            pb::AppIconFormat::Unspecified => return Err(DecodeModelError::UnknownEnum("icon")),
        };
        Self::try_new(format, icon.data).map_err(|_| invalid("icon"))
    }
}

impl TryFrom<pb::AppItem> for AppItem {
    type Error = DecodeModelError;

    /// The item as mimux filed it: clients receive its project, not its path.
    fn try_from(item: pb::AppItem) -> Result<Self, Self::Error> {
        let state = match item.state() {
            pb::AppItemState::NeedsYou => AppItemState::NeedsYou,
            pb::AppItemState::Working => AppItemState::Working,
            pb::AppItemState::Done => AppItemState::Done,
            pb::AppItemState::Unspecified => {
                return Err(DecodeModelError::UnknownEnum("items.state"));
            }
        };
        Ok(Self {
            id: AppItemId::try_new(item.id).map_err(|_| invalid("items.id"))?,
            title: AppItemTitle::try_new(item.title).map_err(|_| invalid("items.title"))?,
            detail: AppItemDetail::try_new(item.detail).map_err(|_| invalid("items.detail"))?,
            state,
            since: item.since_unix_micros.map(AgentTime::from_unix_micros),
            path: None,
            link: AppLink::try_new(item.link).map_err(|_| invalid("items.link"))?,
            project: item
                .project_id
                .map(ProjectId::try_new)
                .transpose()
                .map_err(|_| invalid("items.project_id"))?,
        })
    }
}

impl TryFrom<pb::AppItems> for AppFeed {
    type Error = DecodeModelError;

    fn try_from(feed: pb::AppItems) -> Result<Self, Self::Error> {
        let state = feed.state().try_into()?;
        let count_label = feed.count_label.map(TryInto::try_into).transpose()?;
        let mut items = AppItems::new(count_label);
        for item in feed.items {
            items.push(item.try_into()?).map_err(|_| invalid("items"))?;
        }
        Ok(Self {
            app: AppId::try_new(feed.app_id).map_err(|_| invalid("app_id"))?,
            state,
            icon: feed.icon.map(TryInto::try_into).transpose()?,
            items,
        })
    }
}

impl TryFrom<pb::AppItemsSummary> for AppItemsSummary {
    type Error = DecodeModelError;

    fn try_from(summary: pb::AppItemsSummary) -> Result<Self, Self::Error> {
        let count = |count: u32| usize::try_from(count).map_err(|_| invalid("counts"));
        Ok(Self {
            state: summary.state().try_into()?,
            app: AppId::try_new(summary.app_id).map_err(|_| invalid("app_id"))?,
            count_label: summary.count_label.map(TryInto::try_into).transpose()?,
            counts: AppItemCounts {
                needs_you: count(summary.needs_you)?,
                working: count(summary.working)?,
                done: count(summary.done)?,
            },
        })
    }
}

const fn invalid(field: &'static str) -> DecodeModelError {
    DecodeModelError::InvalidField(field)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn feed() -> AppFeed {
        let mut items = AppItems::new(Some(AppItemCountLabel {
            one: AppItemNoun::try_new("round".to_owned()).unwrap(),
            other: AppItemNoun::try_new("rounds".to_owned()).unwrap(),
        }));
        for (id, state, project) in [
            ("dawn/2", AppItemState::NeedsYou, Some("BS")),
            ("chime/1", AppItemState::Done, None),
        ] {
            items
                .push(AppItem {
                    id: AppItemId::try_new(id.to_owned()).unwrap(),
                    title: AppItemTitle::try_new(format!("Round {id}")).unwrap(),
                    detail: AppItemDetail::try_new("1 of 3 picked".to_owned()).unwrap(),
                    state,
                    since: Some(AgentTime::from_unix_micros(1_000_000)),
                    path: None,
                    link: AppLink::try_new(format!("rounds/{id}/")).unwrap(),
                    project: project.map(|id| ProjectId::try_new(id.to_owned()).unwrap()),
                })
                .unwrap();
        }
        AppFeed {
            app: AppId::try_new("heron".to_owned()).unwrap(),
            state: AppFeedState::Following,
            icon: Some(AppIcon::try_new(AppIconFormat::Svg, b"<svg/>".to_vec()).unwrap()),
            items,
        }
    }

    #[test]
    fn feeds_and_summaries_decode_as_the_server_encodes_them() {
        let feed = feed();
        assert_eq!(
            AppFeed::try_from(pb::AppItems::from(&feed)),
            Ok(feed.clone())
        );
        let summary = AppItemsSummary::new(&feed);
        assert_eq!(
            AppItemsSummary::try_from(pb::AppItemsSummary::from(&feed)),
            Ok(summary)
        );
    }

    #[test]
    fn unknown_states_and_repeated_items_fail_the_response() {
        let mut unknown = pb::AppItems::from(&feed());
        unknown.items[0].state = pb::AppItemState::Unspecified.into();
        assert_eq!(
            AppFeed::try_from(unknown),
            Err(DecodeModelError::UnknownEnum("items.state"))
        );
        let mut repeated = pb::AppItems::from(&feed());
        repeated.items[1].id = repeated.items[0].id.clone();
        assert_eq!(
            AppFeed::try_from(repeated),
            Err(DecodeModelError::InvalidField("items"))
        );
        let mut summary = pb::AppItemsSummary::from(&feed());
        summary.state = pb::AppItemsFeedState::Unspecified.into();
        assert!(AppItemsSummary::try_from(summary).is_err());
    }
}
