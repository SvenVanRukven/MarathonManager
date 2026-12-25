//! Only the Supabase Auth and Data APIs are used. The desktop is not a
//! privileged server; operator sessions and refresh tokens live in memory.

use std::time::{Duration, Instant};

use reqwest::{Client, RequestBuilder, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::Snapshot;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Stop(&'static str),
    #[error("Supabase tijdelijk onbereikbaar")]
    Retry,
    #[error("Baanlijst niet beschikbaar (HTTP {0}). {1}")]
    VenueQuery(u16, &'static str),
}

#[derive(Clone, Copy, PartialEq)]
enum Request {
    Auth,
    Venues,
    Operators,
    Publish,
}

#[derive(Deserialize)]
pub struct OperatorAssignment {
    pub user_id: Uuid,
    pub email: String,
    pub venue_slug: String,
    pub venue_name: String,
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
    // Authentication can succeed even before the website database is ready.
    // A failed lookup must never confer publication rights.
    pub venues: Result<Vec<Venue>, Error>,
    superadmin: bool,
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

    async fn send<T: DeserializeOwned>(
        &self,
        req: RequestBuilder,
        kind: Request,
    ) -> Result<T, Error> {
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
            _ if kind == Request::Auth => Err(Error::Stop("Aanmelden mislukt. Controleer het project en je account.")),
            StatusCode::UNAUTHORIZED => Err(Error::Stop("Sessie verlopen. Meld je opnieuw aan.")),
            _ if kind == Request::Venues => {
                let hint = match status {
                    StatusCode::NOT_FOUND => "Controleer of de Data API aan staat en public.live_operator_venues bestaat in dit project.",
                    StatusCode::FORBIDDEN => "Controleer de leesrechten voor authenticated op live_operator_venues.",
                    StatusCode::BAD_REQUEST | StatusCode::NOT_ACCEPTABLE =>
                        "Controleer de kolommen van live_operator_venues en het public-schema in de Data API.",
                    _ => "Controleer de Live Marathon-migratie en de Data API van dit project.",
                };
                Err(Error::VenueQuery(status.as_u16(), hint))
            }
            _ if kind == Request::Operators => Err(Error::Stop(match status {
                StatusCode::FORBIDDEN => "Geen toegang tot operatorbeheer. Meld je opnieuw aan.",
                StatusCode::NOT_FOUND => "Operatorbeheer is niet beschikbaar in dit project.",
                StatusCode::BAD_REQUEST => "Controleer de baan en het e-mailadres. Het account moet al geregistreerd en bevestigd zijn.",
                _ => "Operatorbeheer mislukt. Vernieuw de lijst en probeer het opnieuw.",
            })),
            StatusCode::FORBIDDEN => Err(Error::Stop("Geen publicatierechten voor deze baan.")),
            StatusCode::NOT_FOUND => Err(Error::Stop("Controleer of de functie publish_live_timing is geïnstalleerd in dit project.")),
            StatusCode::CONFLICT => Err(Error::Stop(
                "Een andere desk heeft de stand gewijzigd. Controleer de baan en meld je opnieuw aan.",
            )),
            _ => Err(Error::Stop(
                "Publicatie geweigerd. Controleer de migratie en de baaninstellingen.",
            )),
        }
    }

    async fn token(&self, grant: &str, payload: Value) -> Result<Tokens, Error> {
        let request = self
            .client
            .post(format!("{}/auth/v1/token?grant_type={grant}", self.url))
            .json(&payload);
        self.send(request, Request::Auth).await
    }

    async fn venues(&self, tokens: &Tokens) -> Result<Vec<Venue>, Error> {
        let request = self
            .client
            .get(format!(
                "{}/rest/v1/live_operator_venues?select=slug,name,allow_names,revision&order=name",
                self.url
            ))
            .bearer_auth(&tokens.access_token);
        let venues: Vec<Venue> = self.send(request, Request::Venues).await?;
        if venues.is_empty() {
            return Err(Error::Stop(
                "Geen baan toegewezen. Vraag de beheerder je account aan een baan te koppelen.",
            ));
        }
        Ok(venues)
    }

    async fn access(&self, tokens: &Tokens) -> (Result<Vec<Venue>, Error>, bool) {
        let venues = self.venues(tokens).await;
        // Older projects only have the publication API. Never let the optional
        // admin lookup replace a venue list or its retryable error.
        let superadmin = self
            .operator_rpc(tokens, "live_is_superadmin", json!({}))
            .await
            .unwrap_or(false);
        (venues, superadmin)
    }

    async fn operator_rpc<T: DeserializeOwned>(
        &self,
        tokens: &Tokens,
        name: &str,
        payload: Value,
    ) -> Result<T, Error> {
        let request = self
            .client
            .post(format!("{}/rest/v1/rpc/{name}", self.url))
            .bearer_auth(&tokens.access_token)
            .json(&payload);
        self.send(request, Request::Operators).await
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
        let renew_at = tokens.renew_at();
        let (venues, superadmin) = api.access(&tokens).await;
        Ok(Self {
            venues,
            superadmin,
            api,
            renew_at,
            tokens,
        })
    }

    async fn renew_if_needed(&mut self) -> Result<(), Error> {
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
        Ok(())
    }

    pub async fn reload_venues(mut self) -> Result<Self, Error> {
        self.renew_if_needed().await?;
        (self.venues, self.superadmin) = self.api.access(&self.tokens).await;
        Ok(self)
    }

    pub fn is_superadmin(&self) -> bool {
        self.superadmin
    }

    async fn admin_rpc<T: DeserializeOwned>(
        &mut self,
        name: &str,
        payload: Value,
    ) -> Result<T, Error> {
        // The role check controls the UI; the server authorizes each RPC.
        if !self.superadmin {
            return Err(Error::Stop("Geen toegang tot operatorbeheer."));
        }
        self.renew_if_needed().await?;
        self.api.operator_rpc(&self.tokens, name, payload).await
    }

    pub async fn list_operators(&mut self) -> Result<Vec<OperatorAssignment>, Error> {
        self.admin_rpc("live_list_operators", json!({})).await
    }

    pub async fn assign_operator(&mut self, email: &str, venue: &str) -> Result<bool, Error> {
        self.admin_rpc(
            "live_assign_operator",
            json!({ "p_email": email.trim(), "p_venue": venue }),
        )
        .await
    }

    /// `None` sends an explicit JSON null to revoke all the user's venue
    /// assignments. Neither scope deletes the account.
    pub async fn remove_operator(&mut self, user: Uuid, venue: Option<&str>) -> Result<u64, Error> {
        self.admin_rpc(
            "live_remove_operator",
            json!({ "p_user": user, "p_venue": venue }),
        )
        .await
    }

    pub(super) async fn write(
        &mut self,
        venue: &str,
        revision: i64,
        request_id: Uuid,
        snapshot: Option<&Snapshot>,
    ) -> Result<i64, Error> {
        self.renew_if_needed().await?;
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
        let confirmed: i64 = self.api.send(request, Request::Publish).await?;
        if revision.checked_add(1) != Some(confirmed) {
            return Err(Error::Stop(
                "Onbekende versie van het livebord. Meld je opnieuw aan.",
            ));
        }
        Ok(confirmed)
    }
}
