use serde::Serialize;
use serde_json::Value;
use url::Url;

use crate::{Error, Transport, transport::Endpoint};

const CITIES: &str = include_str!("../../../src/LiquidDesktop/WeatherCities.zh-CN.tsv");

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub(crate) name: String,
    pub(crate) latitude: f64,
    pub(crate) longitude: f64,
    pub(crate) geoname_id: Option<u32>,
}

impl Place {
    pub fn new(name: impl Into<String>, latitude: f64, longitude: f64) -> Result<Self, Error> {
        let name = name.into();
        if !valid_name(&name)
            || !(-90.0..=90.0).contains(&latitude)
            || !(-180.0..=180.0).contains(&longitude)
        {
            return Err(Error::InvalidPlace);
        }
        Ok(Self {
            name,
            latitude,
            longitude,
            geoname_id: None,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn coordinates(&self) -> (f64, f64) {
        (self.latitude, self.longitude)
    }

    pub fn geoname_id(&self) -> Option<u32> {
        self.geoname_id
    }

    pub(crate) fn uses_china_weather(&self) -> bool {
        let country = self.name.rsplit_once(" · ").map(|(_, country)| country);
        match country {
            Some(country) => country == "中国" || country.eq_ignore_ascii_case("China"),
            None => CITIES.lines().filter_map(read_city).any(|(_, _, city)| {
                (city.latitude - self.latitude).abs() <= 0.01
                    && (city.longitude - self.longitude).abs() <= 0.01
            }),
        }
    }
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.encode_utf16().count() <= 200
        && !name
            .chars()
            .any(|c| c.is_control() || "[]#\"\\".contains(c))
}

fn check_query(query: &str) -> Result<&str, Error> {
    let query = query.trim();
    if !(2..=80).contains(&query.encode_utf16().count()) || query.chars().any(char::is_control) {
        return Err(Error::InvalidQuery);
    }
    Ok(query)
}

fn city_stem(name: &str) -> &str {
    name.strip_suffix('市').unwrap_or(name)
}

fn read_city(line: &str) -> Option<(&str, &str, Place)> {
    let fields: Vec<_> = line.split('\t').collect();
    let [chinese, province, english, latitude, longitude, id] = fields.as_slice() else {
        return None;
    };
    let name = if city_stem(chinese) == city_stem(province) {
        format!("{chinese} · 中国")
    } else {
        format!("{chinese} · {province} · 中国")
    };
    let mut place = Place::new(name, latitude.parse().ok()?, longitude.parse().ok()?).ok()?;
    place.geoname_id = Some(id.parse().ok()?);
    Some((city_stem(chinese), english, place))
}

pub fn search_offline(query: &str) -> Result<Vec<Place>, Error> {
    let query = check_query(query)?;
    Ok(CITIES
        .lines()
        .filter_map(read_city)
        .filter(|(chinese, english, _)| {
            *chinese == city_stem(query) || english.eq_ignore_ascii_case(query)
        })
        .map(|(_, _, place)| place)
        .take(10)
        .collect())
}

fn geocoded(row: &Value) -> Option<Place> {
    let mut parts = vec![row["name"].as_str()?];
    for field in ["admin4", "admin3", "admin2", "admin1", "country"] {
        if let Some(value) = row[field]
            .as_str()
            .filter(|v| !v.trim().is_empty() && !parts.contains(v))
        {
            parts.push(value);
        }
    }
    let mut label = parts.join(" · ");
    if row["feature_code"] == "PPL" {
        label.insert_str(parts[0].len(), "（居民点）");
    }
    let coordinate = |field: &str| {
        row[field]
            .as_f64()
            .or_else(|| row[field].as_str()?.parse().ok())
    };
    let mut place = Place::new(label, coordinate("latitude")?, coordinate("longitude")?).ok()?;
    place.geoname_id = row["id"].as_u64().and_then(|id| u32::try_from(id).ok());
    Some(place)
}

pub(crate) fn search(
    transport: &impl Transport,
    query: &str,
    include_online: bool,
) -> Result<Vec<Place>, Error> {
    let query = check_query(query)?;
    let mut results = search_offline(query)?;
    if !include_online && !results.is_empty() {
        return Ok(results);
    }
    let endpoint = Endpoint::Geocoding;
    let mut url = Url::parse(endpoint.base()).expect("fixed geocoding URL");
    url.query_pairs_mut().extend_pairs([
        ("name", query),
        ("count", "10"),
        ("language", "zh"),
        ("format", "json"),
    ]);
    let body = transport.direct(endpoint, &url).or_else(|error| {
        if error.is_transport() {
            transport.recover(endpoint, &url)
        } else {
            Err(error)
        }
    })?;
    let response: Value = serde_json::from_str(&body).map_err(|_| Error::BadResponse)?;
    if !response.is_object() || response["error"] == true {
        return Err(Error::BadResponse);
    }
    if let Some(rows) = response.get("results") {
        for place in rows
            .as_array()
            .ok_or(Error::BadResponse)?
            .iter()
            .filter_map(geocoded)
            .take(10)
        {
            if !results.iter().any(|other| {
                place.geoname_id.is_some() && place.geoname_id == other.geoname_id
                    || other == &place
                    || (other.name.eq_ignore_ascii_case(&place.name)
                        && other.coordinates() == place.coordinates())
            }) {
                results.push(place);
            }
        }
    }
    Ok(results)
}
