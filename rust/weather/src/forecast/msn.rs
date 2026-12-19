use chrono::{DateTime, NaiveDate};
use serde_json::{Value, json};

use super::{CHINA_OFFSET, FORECAST_LIMIT, Forecast, Icon, Source, extrema, local_time, number};
use crate::{Error, Place, cache};

pub(crate) const PAGE_LIMIT: usize = 2 * 1024 * 1024;

// The public forecast page embeds the displayed metric report in an inert JSON script.
fn page_state(html: &str) -> Result<Value, Error> {
    if html.len() > PAGE_LIMIT {
        return Err(Error::BadResponse);
    }
    for script in html.split("<script").skip(1) {
        let Some((tag, body)) = script.split_once('>') else {
            continue;
        };
        let has_attribute = |name, value| {
            tag.split_ascii_whitespace().any(|attribute| {
                attribute.split_once('=').is_some_and(|(key, raw)| {
                    key.eq_ignore_ascii_case(name) && raw.trim_matches(['"', '\'']) == value
                })
            })
        };
        if has_attribute("id", "redux-data") && has_attribute("type", "application/json") {
            let (data, _) = body.split_once("</script>").ok_or(Error::BadResponse)?;
            return serde_json::from_str(data).map_err(|_| Error::BadResponse);
        }
    }
    Err(Error::BadResponse)
}

fn text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= 64 && !s.chars().any(char::is_control))
}

fn coordinate(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|v| v.is_finite())
}

fn timestamp(value: &Value) -> Option<i64> {
    DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|time| time.timestamp_millis())
}

fn date(value: &Value) -> Option<NaiveDate> {
    Some(local_time(timestamp(value)?, CHINA_OFFSET)?.date())
}

fn sky(caption: &str) -> Icon {
    if caption.contains('雷') {
        Icon::Thunderstorm
    } else if caption.contains(['雪', '雹']) {
        Icon::Snow
    } else if caption.contains("阵雨") {
        Icon::Showers
    } else if caption.contains('雨') {
        Icon::Rain
    } else if caption.contains(['雾', '霾']) {
        Icon::Fog
    } else if caption.contains('阴') {
        Icon::Overcast
    } else if caption.contains('云')
        && (caption.contains('晴') || caption.contains("少云") || caption.contains("局部"))
    {
        Icon::PartlyCloudy
    } else if caption.contains('云') {
        Icon::Cloudy
    } else if caption.contains('晴') {
        Icon::Clear
    } else {
        Icon::Unknown
    }
}

pub(crate) fn from_page(
    html: &str,
    place: &Place,
    fetched_at: i64,
) -> Result<(Forecast, cache::Record), Error> {
    let page = page_state(html)?;
    let state = page
        .pointer("/WeatherData/_@STATE@_")
        .ok_or(Error::BadResponse)?;
    if state["fallbackedLocation"] == true {
        return Err(Error::BadResponse);
    }
    let conditions = &state["currentCondition"];
    let raw = &conditions["currentRaw"];
    let where_observed = &conditions["locationRaw"];
    let today = local_time(fetched_at, CHINA_OFFSET)
        .ok_or(Error::InvalidModelTime)?
        .date();
    let daily = state["forecast"]
        .as_array()
        .and_then(|days| {
            days.iter()
                .find(|d| date(&d["almanac"]["valid"]) == Some(today))
        })
        .unwrap_or(&Value::Null);
    let almanac = &daily["almanac"];
    // Keep only weather measurements. The rest of the page also contains navigation and profile state.
    let data = json!({
        "latitude": coordinate(&where_observed["latitude"]), "longitude": coordinate(&where_observed["longitude"]),
        "unit": text(&conditions["unitsRaw"]["temperature"]), "created": text(&raw["created"]),
        "temp": raw["temp"].as_f64(), "feels": raw["feels"].as_f64(), "rh": raw["rh"].as_f64(),
        "cap": text(&raw["cap"]), "daytime": text(&raw["daytime"]), "provider": text(&state["provider"]["name"]),
        "day": text(&almanac["valid"]), "high": daily["highTemp"].as_f64(), "low": daily["lowTemp"].as_f64(),
        "sunrise": text(&almanac["sunrise"]), "sunset": text(&almanac["sunset"]),
    });
    let sample = parse(&data, place, fetched_at)?;
    let record = cache::Record::new(&sample, data.to_string(), None);
    Ok((sample, record))
}

pub(crate) fn from_cache(body: &str, place: &Place, fetched_at: i64) -> Result<Forecast, Error> {
    if body.len() > FORECAST_LIMIT {
        return Err(Error::InvalidCache);
    }
    let data = serde_json::from_str(body).map_err(|_| Error::InvalidCache)?;
    parse(&data, place, fetched_at)
}

fn parse(data: &Value, place: &Place, fetched_at: i64) -> Result<Forecast, Error> {
    let (lat, lon) = place.coordinates();
    let matches = |key: &str, expected: f64| {
        data[key]
            .as_f64()
            .is_some_and(|value| (value - expected).abs() <= 0.01)
    };
    if data["unit"] != "°C" || !matches("latitude", lat) || !matches("longitude", lon) {
        return Err(Error::BadResponse);
    }
    let updated_at = timestamp(&data["created"]).ok_or(Error::InvalidModelTime)?;
    let caption = text(&data["cap"]);
    let today = local_time(fetched_at, CHINA_OFFSET)
        .ok_or(Error::InvalidModelTime)?
        .date();
    let daily_date = date(&data["day"]).filter(|day| *day == today);
    let sun = |key: &str| {
        let local = local_time(timestamp(&data[key])?, CHINA_OFFSET)?;
        (Some(local.date()) == daily_date).then(|| local.format("%Y-%m-%dT%H:%M").to_string())
    };
    let (high, low) = extrema(
        number(&data["high"], -100., 80.),
        number(&data["low"], -100., 80.),
    );
    let report = Forecast {
        location: place.name().to_owned(),
        source: Source::MsnWeather,
        kind: "observation",
        temp: number(&data["temp"], -100., 80.).ok_or(Error::BadResponse)?,
        feels_like: number(&data["feels"], -120., 100.),
        humidity_percent: number(&data["rh"], 0., 100.),
        code: None,
        icon: sky(caption.unwrap_or_default()),
        condition_text: caption.map(str::to_owned),
        provider: text(&data["provider"]).map(str::to_owned),
        is_day: match data["daytime"].as_str() {
            Some("d") => Some(true),
            Some("n") => Some(false),
            _ => None,
        },
        high: high.filter(|_| daily_date.is_some()),
        low: low.filter(|_| daily_date.is_some()),
        sunrise: sun("sunrise"),
        sunset: sun("sunset"),
        timezone: "Asia/Shanghai".to_owned(),
        utc_offset_seconds: CHINA_OFFSET,
        updated_at,
        fetched_at,
        valid_until: None,
        issued_at: None,
        daily_date,
    };
    if report.expired(fetched_at) {
        return Err(Error::InvalidModelTime);
    }
    Ok(report)
}
