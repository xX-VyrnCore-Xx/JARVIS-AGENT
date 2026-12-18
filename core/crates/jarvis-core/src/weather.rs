//! `weather.now` (ADR-044): the first read-only network connector. Two GETs to Open-Meteo (free,
//! no key). Each destination is decided and audited by the egress policy BEFORE a byte is sent:
//! the connector must be registered, enabled by the owner and allowed for the purpose `weather`.
//! Only the place name and coordinates rounded to two decimals leave the machine.

use jarvis_domain::{DataClass, weather};

use crate::Daemon;
use crate::egress::{EgressError, approve_on};
use crate::http::{self, Endpoint};

/// The purpose both connectors are registered for.
pub const PURPOSE: &str = "weather";
/// Geocoding host.
pub const GEO_HOST: &str = "geocoding-api.open-meteo.com";
/// Forecast host.
pub const API_HOST: &str = "api.open-meteo.com";
/// What the owner acknowledges when enabling the connectors.
pub const NOTICE: &str = "Open-Meteo receives the place name you ask about and its approximate coordinates (two decimals, about 1 km). It needs no account or key and its free tier is for non-commercial use.";

const MAX_BODY: usize = 64 * 1024;

/// Where to reach the two services; tests point it at a loopback server.
#[derive(Debug, Clone)]
pub struct Endpoints {
    /// Geocoding host.
    pub geo_host: String,
    /// Forecast host.
    pub api_host: String,
    /// Port for both.
    pub port: u16,
    /// TLS (always on for the real services).
    pub tls: bool,
}

impl Endpoints {
    /// The real Open-Meteo services.
    #[must_use]
    pub fn open_meteo() -> Self {
        Self {
            geo_host: GEO_HOST.into(),
            api_host: API_HOST.into(),
            port: 443,
            tls: true,
        }
    }
}

fn why(e: &EgressError) -> &'static str {
    match e {
        EgressError::Denied(_) => "egress_denied",
        EgressError::Unavailable => "egress_unavailable",
        EgressError::Transport => "egress_transport",
    }
}

impl Daemon {
    /// Current weather for `place` from the real Open-Meteo services.
    pub(crate) async fn weather_now(&self, place: &str) -> Result<String, &'static str> {
        self.weather_with(&Endpoints::open_meteo(), place).await
    }

    /// Current weather for `place`. Read-only; on any refusal nothing was sent.
    ///
    /// # Errors
    /// A short, stable reason: invalid place, egress refused or unavailable, no match, bad answer.
    pub async fn weather_with(&self, eps: &Endpoints, place: &str) -> Result<String, &'static str> {
        if !weather::valid_place(place) {
            return Err("invalid_place");
        }
        let cleared = approve_on(
            self,
            &eps.geo_host,
            eps.port,
            PURPOSE,
            Some(DataClass::Internal),
            &[place.trim()],
        )
        .await
        .map_err(|e| why(&e))?;
        let name = cleared.messages().first().cloned().unwrap_or_default();
        if !weather::valid_place(&name) {
            return Err("invalid_place");
        }
        let geo = Endpoint {
            host: eps.geo_host.clone(),
            port: eps.port,
            path: format!(
                "/v1/search?name={}&count=1&language=it&format=json",
                weather::encode_query(&name)
            ),
            tls: eps.tls,
            api_key: None,
        };
        let (status, body) = http::get_text(&geo, MAX_BODY)
            .await
            .map_err(|_| "weather_unavailable")?;
        if status != 200 {
            return Err("weather_unavailable");
        }
        let found = weather::parse_place(&body).ok_or("place_not_found")?;
        let coords = format!("{:.2},{:.2}", found.lat, found.lon);
        approve_on(
            self,
            &eps.api_host,
            eps.port,
            PURPOSE,
            Some(DataClass::Internal),
            &[coords.as_str()],
        )
        .await
        .map_err(|e| why(&e))?;
        let api = Endpoint {
            host: eps.api_host.clone(),
            port: eps.port,
            path: format!(
                "/v1/forecast?latitude={:.2}&longitude={:.2}&current=temperature_2m,apparent_temperature,relative_humidity_2m,precipitation,wind_speed_10m,weather_code&timezone=auto",
                found.lat, found.lon
            ),
            tls: eps.tls,
            api_key: None,
        };
        let (status, body) = http::get_text(&api, MAX_BODY)
            .await
            .map_err(|_| "weather_unavailable")?;
        if status != 200 {
            return Err("weather_unavailable");
        }
        let now = weather::parse_conditions(&body).ok_or("weather_unavailable")?;
        Ok(weather::render(&found, &now))
    }
}
