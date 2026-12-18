//! Weather lookups (read-only connector, ADR-044): the pure parts. Query encoding, parsing the
//! Open-Meteo answers and the Italian text the owner reads. No I/O.

use serde_json::Value;

/// A place the geocoder found.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// Display name.
    pub name: String,
    /// Country, when known.
    pub country: String,
    /// Latitude in degrees.
    pub lat: f64,
    /// Longitude in degrees.
    pub lon: f64,
}

/// Current conditions.
#[derive(Debug, Clone, PartialEq)]
pub struct Conditions {
    /// Air temperature, °C.
    pub temp: f64,
    /// Apparent temperature, °C.
    pub feels: f64,
    /// Relative humidity, %.
    pub humidity: f64,
    /// Precipitation, mm.
    pub rain: f64,
    /// Wind, km/h.
    pub wind: f64,
    /// WMO weather code.
    pub code: u32,
}

/// Whether `place` is acceptable as a place name: letters, digits, spaces and `'`, `-`, `,`, `.`.
#[must_use]
pub fn valid_place(place: &str) -> bool {
    let t = place.trim();
    !t.is_empty()
        && t.chars().count() <= 100
        && t.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '\'' | '-' | ',' | '.'))
}

/// Percent-encodes `s` for a URL query value (RFC 3986 unreserved characters stay).
#[must_use]
pub fn encode_query(s: &str) -> String {
    let mut out = String::new();
    for b in s.trim().bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// First result of a geocoding answer.
#[must_use]
pub fn parse_place(json: &str) -> Option<Place> {
    let v: Value = serde_json::from_str(json).ok()?;
    let r = v.get("results")?.as_array()?.first()?;
    let (lat, lon) = (r.get("latitude")?.as_f64()?, r.get("longitude")?.as_f64()?);
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    let text = |k: &str| {
        r.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect::<String>()
    };
    let name = text("name");
    if name.is_empty() {
        return None;
    }
    Some(Place {
        name,
        country: text("country"),
        lat,
        lon,
    })
}

/// Current conditions from a forecast answer.
#[must_use]
pub fn parse_conditions(json: &str) -> Option<Conditions> {
    let v: Value = serde_json::from_str(json).ok()?;
    let c = v.get("current")?;
    let n = |k: &str| c.get(k).and_then(Value::as_f64);
    Some(Conditions {
        temp: n("temperature_2m")?,
        feels: n("apparent_temperature")?,
        humidity: n("relative_humidity_2m")?,
        rain: n("precipitation")?,
        wind: n("wind_speed_10m")?,
        code: u32::try_from(c.get("weather_code")?.as_u64()?).ok()?,
    })
}

/// Italian description of a WMO weather code.
#[must_use]
pub fn describe_code(code: u32) -> &'static str {
    match code {
        0 => "sereno",
        1 => "prevalentemente sereno",
        2 => "parzialmente nuvoloso",
        3 => "coperto",
        45 | 48 => "nebbia",
        51..=57 => "pioggerella",
        61..=67 => "pioggia",
        71..=77 => "neve",
        80..=82 => "rovesci",
        85 | 86 => "rovesci di neve",
        95 => "temporale",
        96 | 99 => "temporale con grandine",
        _ => "condizioni non classificate",
    }
}

/// The line the owner reads.
#[must_use]
pub fn render(p: &Place, c: &Conditions) -> String {
    let country = if p.country.is_empty() {
        String::new()
    } else {
        format!(", {}", p.country)
    };
    format!(
        "{}{}: {}, {:.1} °C (percepita {:.1} °C), umidità {:.0}%, vento {:.0} km/h, precipitazioni {:.1} mm. Fonte: Open-Meteo.",
        p.name,
        country,
        describe_code(c.code),
        c.temp,
        c.feels,
        c.humidity,
        c.wind,
        c.rain
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn places_are_checked_and_encoded() {
        assert!(valid_place("Reggio Emilia"));
        assert!(valid_place("L'Aquila, Italia"));
        for bad in [
            "",
            "  ",
            "a&b=c",
            "x\ny",
            "../etc",
            "<script>",
            &"a".repeat(101),
        ] {
            assert!(!valid_place(bad), "{bad:?}");
        }
        assert_eq!(encode_query("Reggio Emilia"), "Reggio%20Emilia");
        assert_eq!(encode_query("L'Aquila"), "L%27Aquila");
        assert_eq!(encode_query("Forlì"), "Forl%C3%AC");
    }

    #[test]
    fn answers_are_parsed_and_malformed_ones_refused() {
        let g = r#"{"results":[{"name":"Roma","country":"Italia","latitude":41.89,"longitude":12.48}]}"#;
        let p = parse_place(g).unwrap();
        assert_eq!((p.name.as_str(), p.country.as_str()), ("Roma", "Italia"));
        assert!(parse_place(r#"{"results":[]}"#).is_none());
        assert!(parse_place(r#"{}"#).is_none());
        assert!(
            parse_place(r#"{"results":[{"name":"X","latitude":95.0,"longitude":1.0}]}"#).is_none()
        );
        let f = r#"{"current":{"temperature_2m":18.4,"apparent_temperature":17.0,"relative_humidity_2m":62,"precipitation":0.0,"wind_speed_10m":11.2,"weather_code":2}}"#;
        let c = parse_conditions(f).unwrap();
        assert_eq!(c.code, 2);
        let text = render(&p, &c);
        assert!(text.contains("Roma, Italia: parzialmente nuvoloso, 18.4 °C"));
        assert!(text.ends_with("Fonte: Open-Meteo."));
        assert!(parse_conditions(r#"{"current":{"temperature_2m":1}}"#).is_none());
        assert!(parse_conditions("not json").is_none());
    }
}
