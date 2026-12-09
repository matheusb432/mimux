//! Shows the phone card as an iPhone Live Activity through `PushWard`'s
//! [activities API](https://pushward.app/docs/api/activities).

mod key;
mod key_file;

use std::{path::PathBuf, time::Duration};

use anyhow::Context as _;
use key::PushWardKey;
pub use key_file::{PushWardKeyFile, PushWardKeyFileConfigError};
use mimux_application::{
    phone_card::send_policy::PHONE_CARD_STALE_AFTER,
    ports::{PhoneCardAttempts, PhoneCardPublishError, PhoneCardPublisher},
};
use mimux_models::{
    agents::AgentTime,
    phone_card::{
        PhoneCard, PhoneCardBudget, PhoneCardCalls, PhoneCardFailure, PhoneCardTile, PhoneCardTone,
    },
};
use reqwest::{Method, Response, StatusCode, redirect::Policy};
use serde::{Deserialize, Deserializer, Serialize};

use crate::retry_after::retry_after;

const BASE_URL: &str = "https://api.pushward.app";
const CARD_SLUG: &str = "mimux-agents";
const CARD_NAME: &str = "Agents";
const RESPONSE_BYTES_MAX: usize = 64 * 1024;
const REQUEST_DURATION_MAX: Duration = Duration::from_secs(10);
const CONNECT_DURATION_MAX: Duration = Duration::from_secs(5);
const RETRY_WAIT_FIRST: Duration = Duration::from_millis(500);
const ERROR_CODE_QUOTA: &str = "quota.exceeded";

#[derive(Clone)]
pub struct PushWard {
    http: reqwest::Client,
    base_url: String,
    key_path: PathBuf,
    retry_wait_first: Duration,
}

impl PushWard {
    /// Publishes with the key in `key_file`, which each request reads again.
    pub fn new(key_file: PushWardKeyFile) -> anyhow::Result<Self> {
        Self::at(
            BASE_URL.to_owned(),
            key_file.into_path(),
            RETRY_WAIT_FIRST,
            reqwest::Client::builder(),
        )
    }

    fn at(
        base_url: String,
        key_path: PathBuf,
        retry_wait_first: Duration,
        builder: reqwest::ClientBuilder,
    ) -> anyhow::Result<Self> {
        let http = builder
            .timeout(REQUEST_DURATION_MAX)
            .connect_timeout(CONNECT_DURATION_MAX)
            .redirect(Policy::none())
            .user_agent(concat!("mimux/", env!("CARGO_PKG_VERSION")))
            .build()
            .context("could not set up the PushWard client")?;
        Ok(Self {
            http,
            base_url,
            key_path,
            retry_wait_first,
        })
    }

    /// Sends a request, again after a failure that may pass within moments, up to `attempts`
    /// times, recording in `sent` those that may have reached the service.
    async fn send<Body: Serialize + Sync>(
        &self,
        method: Method,
        path: &str,
        body: Option<&Body>,
        attempts: PhoneCardAttempts,
        sent: &mut SentRequests,
    ) -> Result<Response, PublishFailure> {
        let mut wait = self.retry_wait_first;
        let mut attempt = 1;
        loop {
            let failure = match self.send_once(method.clone(), path, body, sent).await {
                Ok(response) => return Ok(response),
                Err(failure) => failure,
            };
            let may_pass = matches!(
                failure.failure,
                PhoneCardFailure::Offline | PhoneCardFailure::Unavailable
            );
            if !may_pass || attempt >= attempts.get() {
                return Err(failure);
            }
            attempt += 1;
            tokio::time::sleep(wait).await;
            wait *= 2;
        }
    }

    async fn send_once<Body: Serialize + Sync>(
        &self,
        method: Method,
        path: &str,
        body: Option<&Body>,
        sent: &mut SentRequests,
    ) -> Result<Response, PublishFailure> {
        let key = PushWardKey::read(self.key_path.clone()).await?;
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base_url))
            .bearer_auth(key.as_str());
        if let Some(body) = body {
            let body = serde_json::to_vec(body)
                .context("could not encode the card")
                .map_err(|error| PublishFailure::new(PhoneCardFailure::Rejected, error))?;
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body);
        }
        let answer = request.send().await;
        if !answer.as_ref().is_err_and(reqwest::Error::is_connect) {
            sent.calls = sent.calls.saturating_add(1);
            sent.may_have_applied |= match &answer {
                Ok(response) => !response.status().is_client_error(),
                Err(_) => true,
            };
        }
        let response = answer.map_err(offline)?;
        match response.status() {
            status if status.is_success() => Ok(response),
            status => Err(refusal(status, response).await),
        }
    }

    async fn patch_card<Body: Serialize + Sync>(
        &self,
        body: &Body,
        attempts: PhoneCardAttempts,
        sent: &mut SentRequests,
    ) -> Result<(), PublishFailure> {
        self.send(
            Method::PATCH,
            &format!("/activities/{CARD_SLUG}"),
            Some(body),
            attempts,
            sent,
        )
        .await
        .map(drop)
    }

    async fn read_usage(&self) -> Result<PhoneCardBudget, PublishFailure> {
        let response = self
            .send(
                Method::GET,
                "/auth/me",
                None::<&()>,
                PhoneCardAttempts::MAX,
                &mut SentRequests::default(),
            )
            .await?;
        let body = read_bounded(response).await?;
        serde_json::from_slice::<Account>(&body)
            .context("could not decode the PushWard account")
            .map_err(|error| PublishFailure::new(PhoneCardFailure::AccountUnreadable, error))
            .map(Account::budget)
    }
}

impl PhoneCardPublisher for PushWard {
    async fn is_configured(&self) -> bool {
        tokio::fs::try_exists(&self.key_path).await.unwrap_or(true)
    }

    async fn usage(&self) -> Result<PhoneCardBudget, PhoneCardPublishError> {
        self.read_usage()
            .await
            .map_err(|failure| failure.after(SentRequests::default()))
    }

    async fn start(
        &self,
        card: &PhoneCard,
        attempts: PhoneCardAttempts,
    ) -> Result<PhoneCardCalls, PhoneCardPublishError> {
        let mut sent = SentRequests::default();
        let created = self
            .send(
                Method::POST,
                "/activities",
                Some(&NewActivity::default()),
                attempts,
                &mut sent,
            )
            .await;
        // Creating the activity shows nothing on the phone.
        sent.may_have_applied = false;
        let started = match created {
            Ok(_) => {
                self.patch_card(&ActivityUpdate::from_card(card), attempts, &mut sent)
                    .await
            }
            Err(failure) => Err(failure),
        };
        finish(started, sent)
    }

    async fn update(
        &self,
        card: &PhoneCard,
        attempts: PhoneCardAttempts,
    ) -> Result<PhoneCardCalls, PhoneCardPublishError> {
        let mut sent = SentRequests::default();
        let updated = self
            .patch_card(&ActivityUpdate::from_card(card), attempts, &mut sent)
            .await;
        finish(updated, sent)
    }

    async fn end(
        &self,
        attempts: PhoneCardAttempts,
    ) -> Result<PhoneCardCalls, PhoneCardPublishError> {
        let mut sent = SentRequests::default();
        let ended = self.patch_card(&ActivityEnd {}, attempts, &mut sent).await;
        match ended {
            Err(failure) if failure.failure == PhoneCardFailure::CardGone => finish(Ok(()), sent),
            ended => finish(ended, sent),
        }
    }
}

fn finish(
    outcome: Result<(), PublishFailure>,
    sent: SentRequests,
) -> Result<PhoneCardCalls, PhoneCardPublishError> {
    match outcome {
        Ok(()) => Ok(PhoneCardCalls::new(sent.calls)),
        Err(failure) => Err(failure.after(sent)),
    }
}

/// What the requests of one operation may have done, however it ends.
#[derive(Clone, Copy, Debug, Default)]
struct SentRequests {
    /// Those that may have reached the service.
    calls: u32,
    /// Whether the service took one, or may have.
    may_have_applied: bool,
}

#[derive(Debug)]
struct PublishFailure {
    failure: PhoneCardFailure,
    detail: anyhow::Error,
}

impl PublishFailure {
    const fn new(failure: PhoneCardFailure, detail: anyhow::Error) -> Self {
        Self { failure, detail }
    }

    fn after(self, sent: SentRequests) -> PhoneCardPublishError {
        PhoneCardPublishError {
            failure: self.failure,
            calls: PhoneCardCalls::new(sent.calls),
            may_have_applied: sent.may_have_applied,
            detail: self.detail,
        }
    }
}

fn offline(error: reqwest::Error) -> PublishFailure {
    PublishFailure::new(PhoneCardFailure::Offline, error.without_url().into())
}

async fn refusal(status: StatusCode, response: Response) -> PublishFailure {
    let failure = match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => PhoneCardFailure::KeyRefused,
        StatusCode::NOT_FOUND => PhoneCardFailure::CardGone,
        StatusCode::CONFLICT => PhoneCardFailure::CardLimit,
        StatusCode::TOO_MANY_REQUESTS => too_many_requests(response).await,
        status if status.is_client_error() => PhoneCardFailure::Rejected,
        _ => PhoneCardFailure::Unavailable,
    };
    PublishFailure::new(failure, anyhow::anyhow!("PushWard returned HTTP {status}"))
}

async fn too_many_requests(response: Response) -> PhoneCardFailure {
    let retry_after = retry_after(response.headers(), jiff::Timestamp::now());
    let problem = match read_bounded(response).await {
        Ok(body) => serde_json::from_slice::<Problem>(&body).unwrap_or_default(),
        Err(_) => Problem::default(),
    };
    if problem.code.as_deref() == Some(ERROR_CODE_QUOTA) {
        PhoneCardFailure::QuotaSpent {
            resets_at: problem.reset_at.as_deref().and_then(parse_time),
        }
    } else {
        PhoneCardFailure::RateLimited { retry_after }
    }
}

async fn read_bounded(mut response: Response) -> Result<Vec<u8>, PublishFailure> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(offline)? {
        body.extend_from_slice(&chunk);
        if body.len() > RESPONSE_BYTES_MAX {
            return Err(PublishFailure::new(
                PhoneCardFailure::Unavailable,
                anyhow::anyhow!("PushWard's answer exceeded {RESPONSE_BYTES_MAX} bytes"),
            ));
        }
    }
    Ok(body)
}

fn parse_time(value: &str) -> Option<AgentTime> {
    let time = value.parse::<jiff::Timestamp>().ok()?;
    Some(AgentTime::from_unix_micros(time.as_microsecond()))
}

/// A refusal's [problem details](https://pushward.app/docs/api/activities#errors).
#[derive(Default, Deserialize)]
struct Problem {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    reset_at: Option<String>,
}

#[derive(Deserialize)]
struct Account {
    live_activity_updates_used: u32,
    /// Absent while the plan caps no updates; a limit that is no number is refused.
    #[serde(default, deserialize_with = "deserialize_present")]
    live_activity_updates_limit: Option<u32>,
    #[serde(default)]
    quota_resets_at: Option<String>,
}

fn deserialize_present<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u32>, D::Error> {
    u32::deserialize(deserializer).map(Some)
}

impl Account {
    fn budget(self) -> PhoneCardBudget {
        PhoneCardBudget::from_usage(
            self.live_activity_updates_used,
            self.live_activity_updates_limit,
            self.quota_resets_at.as_deref().and_then(parse_time),
        )
    }
}

#[derive(Serialize)]
struct NewActivity {
    slug: &'static str,
    name: &'static str,
    stale_ttl: u64,
    dismissal_ttl: u64,
}

impl Default for NewActivity {
    fn default() -> Self {
        Self {
            slug: CARD_SLUG,
            name: CARD_NAME,
            stale_ttl: PHONE_CARD_STALE_AFTER.as_secs(),
            dismissal_ttl: 0,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "state", rename = "ongoing")]
struct ActivityUpdate {
    content: Board,
}

#[derive(Serialize)]
#[serde(tag = "template", rename = "board")]
struct Board {
    accent_color: &'static str,
    tiles: [BoardTile; 3],
}

#[derive(Serialize)]
struct BoardTile {
    label: &'static str,
    value: String,
}

impl ActivityUpdate {
    fn from_card(card: &PhoneCard) -> Self {
        Self {
            content: Board {
                accent_color: match card.tone() {
                    PhoneCardTone::Calm => "teal",
                    PhoneCardTone::NeedsOwner => "orange",
                },
                tiles: card.tiles().map(BoardTile::from),
            },
        }
    }
}

impl From<PhoneCardTile> for BoardTile {
    fn from(tile: PhoneCardTile) -> Self {
        Self {
            label: tile.kind.label(),
            value: tile.count.to_string(),
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "state", rename = "ended")]
struct ActivityEnd {}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests;
