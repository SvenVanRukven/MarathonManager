//! Only the Supabase Auth and Data APIs are used. The desktop is not a
//! privileged server; operator sessions and refresh tokens live in memory.

use std::time::{Duration, Instant};

use reqwest::{Client, RequestBuilder, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::json;
use uuid::Uuid;

use super::Snapshot;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Stop(&'static str),
    #[error("Supabase tijdelijk onbereikbaar")]
    Retry,
}

#[derive(Clone, Deserialize)]
pub struct Venue {
    pub slug: String,
    pub name: String,
    pub allow_names: bool,
    pub revision: i64,
}

struct Api {
    url: String,
    key: String,
    client: Client,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
}

pub struct Operator {
    pub venues: Vec<Venue>,
    api: Api,
    tokens: Tokens,
    renew_at: Instant,
}

impl Api {
    fn new(url: &str, key: &str) -> Result<Self, Error> {
        let invalid = Error::Stop("Gebruik de HTTPS-project-URL van Supabase.");
        let url = Url::parse(url.trim()).map_err(|_| invalid)?;
        let hosted =
            url.scheme() == "https" && url.host_str().is_some_and(|h| h.ends_with(".supabase.co"));
        let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"))
            && url.scheme() == "http";
        if !(hosted || local)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::Stop("Ongeldige Supabase-project-URL."));
        }
        let key = key.trim();
        if !key.starts_with("sb_publishable_") || key.contains(char::is_whitespace) {
            return Err(Error::Stop("Gebruik alleen een sb_publishable_… sleutel."));
        }
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| Error::Stop("Kan HTTPS niet initialiseren."))?;
        Ok(Self {
            url: url.origin().ascii_serialization(),
            key: key.to_owned(),
            client,
        })
    }

    async fn send<T: DeserializeOwned>(&self, req: RequestBuilder, auth: bool) -> Result<T, Error> {
        let response = req
            .header("apikey", &self.key)
            .send()
            .await
            .map_err(|_| Error::Retry)?;
        let status = response.status();
        // Do not display response bodies, URLs or authorization headers in the desk.
        match status {
            StatusCode::OK => response.json().await.map_err(|_| {
                Error::Stop("Onverwacht antwoord. Controleer het project en de migratie.")
            }),
            StatusCode::TOO_MANY_REQUESTS | StatusCode::REQUEST_TIMEOUT => Err(Error::Retry),
            s if s.is_server_error() => Err(Error::Retry),
            _ if auth => Err(Error::Stop("Aanmelden mislukt. Controleer het project en je account.")),
            StatusCode::UNAUTHORIZED => Err(Error::Stop("Sessie verlopen. Meld je opnieuw aan.")),
            StatusCode::FORBIDDEN => Err(Error::Stop("Geen publicatierechten voor deze baan.")),
            StatusCode::CONFLICT => Err(Error::Stop(
                "Een andere desk heeft de stand gewijzigd. Controleer de baan en meld je opnieuw aan.",
            )),
            _ => Err(Error::Stop(
                "Publicatie geweigerd. Controleer de migratie en de baaninstellingen.",
            )),
        }
    }

    async fn token(&self, grant: &str, payload: serde_json::Value) -> Result<Tokens, Error> {
        let request = self
            .client
            .post(format!("{}/auth/v1/token?grant_type={grant}", self.url))
            .json(&payload);
        self.send(request, true).await
    }
}

impl Tokens {
    fn renew_at(&self) -> Instant {
        Instant::now() + Duration::from_secs(self.expires_in.clamp(1, 86400).saturating_sub(60))
    }
}

impl Operator {
    pub async fn login(url: &str, key: &str, email: &str, password: &str) -> Result<Self, Error> {
        let api = Api::new(url, key)?;
        if email.trim().is_empty() || password.is_empty() {
            return Err(Error::Stop("Vul je e-mailadres en wachtwoord in."));
        }
        let tokens = api
            .token(
                "password",
                json!({ "email": email.trim(), "password": password }),
            )
            .await?;
        let request = api
            .client
            .get(format!(
                "{}/rest/v1/live_operator_venues?select=slug,name,allow_names,revision&order=name",
                api.url
            ))
            .bearer_auth(&tokens.access_token);
        let venues: Vec<Venue> = api.send(request, false).await?;
        if venues.is_empty() {
            return Err(Error::Stop("Aan dit account is nog geen baan toegewezen."));
        }
        Ok(Self {
            venues,
            api,
            renew_at: tokens.renew_at(),
            tokens,
        })
    }

    pub(super) async fn write(
        &mut self,
        venue: &str,
        revision: i64,
        request_id: Uuid,
        snapshot: Option<&Snapshot>,
    ) -> Result<i64, Error> {
        if Instant::now() >= self.renew_at {
            self.tokens = self
                .api
                .token(
                    "refresh_token",
                    json!({ "refresh_token": self.tokens.refresh_token }),
                )
                .await?;
            self.renew_at = self.tokens.renew_at();
        }
        let request = self
            .api
            .client
            .post(format!("{}/rest/v1/rpc/publish_live_timing", self.api.url))
            .bearer_auth(&self.tokens.access_token)
            .json(&json!({
                "p_venue": venue,
                "p_expected": revision,
                "p_request": request_id,
                "p_snapshot": snapshot,
            }));
        let confirmed: i64 = self.api.send(request, false).await?;
        if revision.checked_add(1) != Some(confirmed) {
            return Err(Error::Stop(
                "Onbekende versie van het livebord. Meld je opnieuw aan.",
            ));
        }
        Ok(confirmed)
    }
}
