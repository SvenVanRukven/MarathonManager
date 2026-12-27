//! Read confirmed marathon start lists from Vantage Manager Cloud.
//! The desk signs in with the operator's own manager account. The password is
//! not stored.

use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::{Client, StatusCode};
use serde::Deserialize;

pub const DEFAULT_BASE: &str = "https://emandovantage.com";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Message(String),
}

#[derive(Clone, Debug)]
pub struct Competition {
    pub id: String,
    pub name: String,
    pub venue: String,
    pub starts: Option<DateTime<Utc>>,
    pub discipline: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartRider {
    pub relnr: String,
    pub bib: String,
    pub name: String,
    pub club: String,
    pub category: String,
    pub transponder: Option<String>,
}

pub struct Session {
    base: String,
    token: String,
    client: Client,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    error_description: Option<String>,
}

#[derive(Deserialize)]
struct CompetitionDto {
    id: String,
    name: Option<String>,
    starts: Option<DateTime<Utc>>,
    discipline: Option<String>,
    location: Option<String>,
    venue: Option<VenueDto>,
}

#[derive(Deserialize)]
struct VenueDto {
    name: Option<String>,
}

#[derive(Deserialize)]
struct CompetitorGroup {
    #[serde(default, alias = "groupName", alias = "title", alias = "description")]
    name: Option<String>,
    competitors: Option<Vec<CompetitorDto>>,
}

#[derive(Deserialize)]
struct CompetitorDto {
    #[serde(rename = "licenseKey")]
    license_key: Option<String>,
    #[serde(rename = "fullName")]
    full_name: Option<String>,
    #[serde(rename = "startNumber")]
    start_number: Option<i64>,
    #[serde(rename = "clubFullName")]
    club_full_name: Option<String>,
    #[serde(rename = "transponder1")]
    transponder1: Option<String>,
    #[serde(rename = "transponder2")]
    transponder2: Option<String>,
    #[serde(
        default,
        alias = "contestName",
        alias = "groupName",
        alias = "category"
    )]
    category: Option<String>,
    status: Option<i64>,
}

impl Session {
    pub async fn login(base: &str, username: &str, password: &str) -> Result<Self, Error> {
        let username = username.trim();
        if username.is_empty() || password.is_empty() {
            return Err(Error::Message(
                "Vul het Vantage-e-mailadres en wachtwoord in.".into(),
            ));
        }
        let client = client()?;
        let base = normalize_base(base)?;
        let response = client
            .post(format!("{base}/api/token"))
            .form(&[
                ("grant_type", "password"),
                ("username", username),
                ("password", password),
                ("client_id", "Manager"),
            ])
            .send()
            .await
            .map_err(|_| Error::Message("Vantage is niet bereikbaar.".into()))?;
        let status = response.status();
        let body = response
            .json::<TokenResponse>()
            .await
            .map_err(|_| Error::Message("Vantage gaf geen geldig aanmeldantwoord.".into()))?;
        if !status.is_success() {
            let detail = body
                .error_description
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| "Aanmelden bij Vantage is mislukt.".into());
            return Err(Error::Message(detail));
        }
        let token = body
            .access_token
            .filter(|token| !token.trim().is_empty())
            .ok_or_else(|| Error::Message("Vantage gaf geen toegangstoken.".into()))?;
        Ok(Self {
            base,
            token,
            client,
        })
    }

    pub async fn competitions(&self) -> Result<Vec<Competition>, Error> {
        let rows: Vec<CompetitionDto> = self.get("/api/competitions/editable").await?;
        let mut competitions: Vec<Competition> = rows
            .into_iter()
            .filter(|row| {
                row.discipline
                    .as_deref()
                    .is_some_and(|discipline| discipline == "SpeedSkating.Marathon")
            })
            .map(|row| Competition {
                id: row.id,
                name: row.name.unwrap_or_default(),
                venue: row
                    .venue
                    .and_then(|venue| venue.name)
                    .filter(|name| !name.trim().is_empty())
                    .or(row.location)
                    .unwrap_or_default(),
                starts: row.starts,
                discipline: row.discipline.unwrap_or_default(),
            })
            .collect();
        competitions.sort_by(|a, b| b.starts.cmp(&a.starts).then(a.name.cmp(&b.name)));
        Ok(competitions)
    }

    pub async fn confirmed_riders(&self, competition_id: &str) -> Result<Vec<StartRider>, Error> {
        let id = competition_id.trim();
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            return Err(Error::Message("Kies eerst een Vantage-wedstrijd.".into()));
        }
        let groups: Vec<CompetitorGroup> = self
            .get(&format!("/api/competitions/{id}/competitors"))
            .await?;
        let mut riders = Vec::new();
        for group in groups {
            let group_name = group.name.unwrap_or_default();
            for competitor in group.competitors.unwrap_or_default() {
                if competitor.status != Some(1) {
                    continue;
                }
                if let Some(rider) = start_rider(competitor, &group_name) {
                    riders.push(rider);
                }
            }
        }
        riders.sort_by(|a, b| a.bib.cmp(&b.bib).then(a.relnr.cmp(&b.relnr)));
        Ok(riders)
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, Error> {
        let response = self
            .client
            .get(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|_| Error::Message("Vantage is niet bereikbaar.".into()))?;
        if response.status() == StatusCode::UNAUTHORIZED {
            return Err(Error::Message(
                "De Vantage-aanmelding is verlopen. Meld opnieuw aan.".into(),
            ));
        }
        if !response.status().is_success() {
            return Err(Error::Message(format!(
                "Vantage gaf HTTP {}.",
                response.status().as_u16()
            )));
        }
        response
            .json()
            .await
            .map_err(|_| Error::Message("Vantage gaf geen geldige wedstrijdgegevens.".into()))
    }
}

fn start_rider(competitor: CompetitorDto, group_name: &str) -> Option<StartRider> {
    let relnr = competitor.license_key?.trim().to_owned();
    let name = competitor.full_name?.trim().to_owned();
    let bib = competitor.start_number?.to_string();
    if relnr.is_empty() || name.is_empty() || bib.is_empty() {
        return None;
    }
    let chips: Vec<String> = [competitor.transponder1, competitor.transponder2]
        .into_iter()
        .flatten()
        .map(|chip| chip.trim().to_owned())
        .filter(|chip| !chip.is_empty())
        .collect();
    let category = competitor
        .category
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(group_name.trim())
        .to_owned();
    Some(StartRider {
        relnr,
        bib,
        name,
        club: competitor
            .club_full_name
            .unwrap_or_default()
            .trim()
            .to_owned(),
        category,
        transponder: if chips.is_empty() {
            None
        } else {
            Some(chips.join(", "))
        },
    })
}

fn client() -> Result<Client, Error> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| Error::Message("Kan HTTPS niet initialiseren.".into()))
}

fn normalize_base(base: &str) -> Result<String, Error> {
    let base = base.trim().trim_end_matches('/');
    let url =
        reqwest::Url::parse(base).map_err(|_| Error::Message("Ongeldige Vantage-URL.".into()))?;
    let hosted = url.scheme() == "https" && url.host_str() == Some("emandovantage.com");
    let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost")) && url.scheme() == "http";
    if !(hosted || local) || url.path() != "/" || url.query().is_some() {
        return Err(Error::Message("Ongeldige Vantage-URL.".into()));
    }
    Ok(url.origin().ascii_serialization())
}

pub fn base_url() -> String {
    std::env::var("VANTAGE_URL").unwrap_or_else(|_| DEFAULT_BASE.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn confirmed_status_maps_license_name_bib_and_both_chips() {
        let rider = start_rider(
            CompetitorDto {
                license_key: Some("12345678".into()),
                full_name: Some("Anna de Vries".into()),
                start_number: Some(12),
                club_full_name: Some("IJC Test".into()),
                transponder1: Some("AB-10001".into()),
                transponder2: Some("AB-10002".into()),
                category: None,
                status: Some(1),
            },
            "Dames",
        )
        .unwrap();
        assert_eq!(rider.relnr, "12345678");
        assert_eq!(rider.bib, "12");
        assert_eq!(rider.category, "Dames");
        assert_eq!(rider.transponder.as_deref(), Some("AB-10001, AB-10002"));
    }

    #[tokio::test]
    async fn login_lists_marathon_competitions_and_confirmed_riders() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = vec![0; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]);
                    let (status, body) = if request.starts_with("POST /api/token") {
                        ("200 OK", r#"{"access_token":"tok","token_type":"bearer"}"#)
                    } else if request.starts_with("GET /api/competitions/editable") {
                        (
                            "200 OK",
                            r#"[{"id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","name":"Marathon Cup","starts":"2027-01-02T13:45:00Z","discipline":"SpeedSkating.Marathon","venue":{"name":"Thialf"}},{"id":"bbbbbbbb-bbbb-cccc-dddd-eeeeeeeeeeee","name":"Inline","discipline":"SpeedSkating.Inline"}]"#,
                        )
                    } else if request.contains("/competitors") {
                        (
                            "200 OK",
                            r#"[{"name":"Dames","competitors":[{"licenseKey":"12345678","fullName":"Anna de Vries","startNumber":12,"clubFullName":"IJC Test","transponder1":"AB-10001","transponder2":"AB-10002","status":1},{"licenseKey":"87654321","fullName":"Reserve","startNumber":13,"status":0}]},{"name":"Heren","competitors":[{"licenseKey":"22345678","fullName":"Bram de Vries","startNumber":12,"clubFullName":"IJC Test","transponder1":"AB-10003","status":1}]}]"#,
                        )
                    } else {
                        ("404 Not Found", "{}")
                    };
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });
        let base = format!("http://{addr}");
        let session = Session::login(&base, "desk@example.test", "secret")
            .await
            .unwrap();
        let competitions = session.competitions().await.unwrap();
        assert_eq!(competitions.len(), 1);
        assert_eq!(competitions[0].venue, "Thialf");
        let riders = session.confirmed_riders(&competitions[0].id).await.unwrap();
        assert_eq!(riders.len(), 2);
        assert_eq!(riders[0].name, "Anna de Vries");
        assert_eq!(riders[0].category, "Dames");
        assert_eq!(riders[1].bib, "12");
        assert_eq!(riders[1].category, "Heren");
    }
}
