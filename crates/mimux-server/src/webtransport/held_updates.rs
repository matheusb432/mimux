//! Answers a reopened feed whose client already holds the first response with a response that
//! says so, instead of resending it.

use futures_util::StreamExt as _;
use mimux_wire::{feed_fingerprint::FeedFingerprint, pb};

use super::Updates;

/// A feed response that can stand for "the client keeps what it holds".
pub(super) trait UnchangedResponse: prost::Message + Sized {
    fn unchanged() -> Self;
}

/// Replaces the first update with [`UnchangedResponse::unchanged`] when its encoding has the
/// fingerprint the client holds; later updates pass through.
pub(super) fn answer_held<T: UnchangedResponse + Send + 'static>(
    updates: Updates<T>,
    held: Option<FeedFingerprint>,
) -> Updates<T> {
    let Some(held) = held else {
        return updates;
    };
    let mut first = Some(held);
    Box::pin(updates.map(move |update| match (first.take(), update) {
        (Some(held), Ok(response))
            if FeedFingerprint::from_encoded(&response.encode_to_vec()) == held =>
        {
            Ok(T::unchanged())
        }
        (_, update) => update,
    }))
}

impl UnchangedResponse for pb::WatchSystemSettingsResponse {
    fn unchanged() -> Self {
        Self {
            unchanged: true,
            ..Self::default()
        }
    }
}

impl UnchangedResponse for pb::WatchRemoteHostsResponse {
    fn unchanged() -> Self {
        Self {
            unchanged: true,
            ..Self::default()
        }
    }
}

impl UnchangedResponse for pb::WatchProfileTerminalTabsResponse {
    fn unchanged() -> Self {
        Self {
            unchanged: true,
            ..Self::default()
        }
    }
}

impl UnchangedResponse for pb::WatchAppItemsResponse {
    fn unchanged() -> Self {
        Self {
            unchanged: true,
            ..Self::default()
        }
    }
}

impl UnchangedResponse for pb::WatchAgentsResponse {
    fn unchanged() -> Self {
        Self {
            unchanged: true,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use futures_util::stream;
    use prost::Message as _;

    use super::*;

    fn hosts(names: &[&str]) -> pb::WatchRemoteHostsResponse {
        pb::WatchRemoteHostsResponse {
            remote_hosts: names
                .iter()
                .map(|host| pb::RemoteHostSessions {
                    host: (*host).to_owned(),
                    ..Default::default()
                })
                .collect(),
            unchanged: false,
        }
    }

    async fn answered(
        held: Option<FeedFingerprint>,
        updates: Vec<pb::WatchRemoteHostsResponse>,
    ) -> Vec<pb::WatchRemoteHostsResponse> {
        answer_held(Box::pin(stream::iter(updates.into_iter().map(Ok))), held)
            .map(Result::unwrap)
            .collect()
            .await
    }

    fn fingerprint(response: &pb::WatchRemoteHostsResponse) -> FeedFingerprint {
        FeedFingerprint::from_encoded(&response.encode_to_vec())
    }

    #[tokio::test]
    async fn a_held_first_update_becomes_unchanged_and_later_ones_pass() {
        let first = hosts(&["gus"]);
        let answered = answered(
            Some(fingerprint(&first)),
            vec![first.clone(), first.clone()],
        )
        .await;
        assert_eq!(answered, [pb::WatchRemoteHostsResponse::unchanged(), first]);
    }

    #[tokio::test]
    async fn a_first_update_that_moved_since_or_without_a_held_one_goes_whole() {
        let first = hosts(&["gus", "tower"]);
        let moved = answered(Some(fingerprint(&hosts(&["gus"]))), vec![first.clone()]).await;
        assert_eq!(moved, std::slice::from_ref(&first));
        assert_eq!(answered(None, vec![first.clone()]).await, [first]);
    }
}
