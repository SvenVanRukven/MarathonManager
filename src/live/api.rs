//! Live Marathon uses the project URL and publishable key. The desktop is not
//! a privileged server and does not sign in.

use std::time::Duration;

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
    #[error("Baanlijst niet beschikbaar (HTTP {0}). {1}")]
    VenueQuery(u16, &'static str),
}

#[derive(Clone, Copy, PartialEq)]
enum Request {
    Venues,
    Publish,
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

pub struct Board {
    pub venues: Vec<Venue>,
    api: Api,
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
            _ if kind == Request::Venues => {
                let hint = match status {
                    StatusCode::NOT_FOUND => "Controleer of de Data API aan staat en public.live_publish_venues bestaat in dit project.",
                    StatusCode::FORBIDDEN => "Controleer de leesrechten voor de publishable key op live_publish_venues.",
                    StatusCode::BAD_REQUEST | StatusCode::NOT_ACCEPTABLE =>
                        "Controleer de kolommen van live_publish_venues en het public-schema in de Data API.",
                    _ => "Controleer de Live Marathon-migratie en de Data API van dit project.",
                };
                Err(Error::VenueQuery(status.as_u16(), hint))
            }
            StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED => Err(Error::Stop(
                "Publiceren is niet toegestaan. Controleer de migratie voor de publishable key.",
            )),
            StatusCode::NOT_FOUND => Err(Error::Stop(
                "Controleer of de functie publish_live_timing is geïnstalleerd in dit project.",
            )),
            StatusCode::CONFLICT => Err(Error::Stop(
                "Een andere desk heeft de stand gewijzigd. Controleer de baan en verbind opnieuw.",
            )),
            _ => Err(Error::Stop(
                "Publicatie geweigerd. Controleer de migratie en de baaninstellingen.",
            )),
        }
    }

    async fn venues(&self) -> Result<Vec<Venue>, Error> {
        let request = self.client.get(format!(
            "{}/rest/v1/live_publish_venues?select=slug,name,allow_names,revision&order=name",
            self.url
        ));
        let venues: Vec<Venue> = self.send(request, Request::Venues).await?;
        if venues.is_empty() {
            return Err(Error::Stop(
                "Geen baan geregistreerd. Voeg eerst een baan toe in het Supabase-project.",
            ));
        }
        Ok(venues)
    }
}

impl Board {
    pub async fn connect(url: &str, key: &str) -> Result<Self, Error> {
        let api = Api::new(url, key)?;
        let venues = api.venues().await?;
        Ok(Self { venues, api })
    }

    pub async fn reload(mut self) -> Result<Self, Error> {
        self.venues = self.api.venues().await?;
        Ok(self)
    }

    pub(super) async fn write(
        &mut self,
        venue: &str,
        revision: i64,
        request_id: Uuid,
        snapshot: Option<&Snapshot>,
    ) -> Result<i64, Error> {
        let request = self
            .api
            .client
            .post(format!("{}/rest/v1/rpc/publish_live_timing", self.api.url))
            .json(&json!({
                "p_venue": venue,
                "p_expected": revision,
                "p_request": request_id,
                "p_snapshot": snapshot,
            }));
        let confirmed: i64 = self.api.send(request, Request::Publish).await?;
        if revision.checked_add(1) != Some(confirmed) {
            return Err(Error::Stop(
                "Onbekende versie van het livebord. Verbind opnieuw.",
            ));
        }
        Ok(confirmed)
    }
}
