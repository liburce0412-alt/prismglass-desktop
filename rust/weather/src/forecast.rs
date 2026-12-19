use chrono::{DateTime, NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, Place, transport::Endpoint};

pub(crate) mod msn;

pub(crate) const HOUR: i64 = 3_600_000;
pub(crate) const FORECAST_LIMIT: usize = 65_536;
const CHINA_OFFSET: i32 = 28_800;
const MAX_UNIX_SECONDS: i64 = 4_102_444_800;
const SEVEN_TIMER_SLOT: i64 = 3 * HOUR;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    #[serde(rename = "MSN 天气")]
    MsnWeather,
    #[serde(rename = "CMA GRAPES · Open-Meteo")]
    CmaGrapes,
    #[serde(rename = "Open-Meteo")]
    OpenMeteo,
    #[serde(rename = "7Timer! · NOAA GFS")]
    SevenTimer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Icon {
    Clear,
    PartlyCloudy,
    Cloudy,
    Overcast,
    Fog,
    Rain,
    Snow,
    Showers,
    Thunderstorm,
    Unknown,
}

impl Icon {
    fn from_code(code: Option<u8>) -> Self {
        match code {
            Some(0) => Self::Clear,
            Some(1) => Self::PartlyCloudy,
            Some(2) => Self::Cloudy,
            Some(3) => Self::Overcast,
            Some(45 | 48) => Self::Fog,
            Some(51 | 53 | 55 | 56 | 57 | 61 | 63 | 65 | 66 | 67) => Self::Rain,
            Some(71 | 73 | 75 | 77 | 85 | 86) => Self::Snow,
            Some(80 | 81 | 82) => Self::Showers,
            Some(95 | 96 | 99) => Self::Thunderstorm,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Forecast {
    pub location: String,
    pub source: Source,
    pub kind: &'static str,
    pub temp: f64,
    pub feels_like: Option<f64>,
    pub humidity_percent: Option<f64>,
    pub code: Option<u8>,
    pub icon: Icon,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    pub is_day: Option<bool>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub sunrise: Option<String>,
    pub sunset: Option<String>,
    pub timezone: String,
    pub utc_offset_seconds: i32,
    pub updated_at: i64,
    pub fetched_at: i64,
    pub valid_until: Option<i64>,
    pub issued_at: Option<i64>,
    #[serde(skip)]
    daily_date: Option<NaiveDate>,
}

impl Forecast {
    pub fn source_label(&self) -> String {
        match self.source {
            Source::MsnWeather => self.provider.as_ref().map_or_else(
                || "微软天气".to_owned(),
                |provider| format!("微软天气 · {provider}"),
            ),
            Source::CmaGrapes => "CMA GRAPES · Open-Meteo".into(),
            Source::OpenMeteo => "Open-Meteo".into(),
            Source::SevenTimer => "7Timer! · NOAA GFS".into(),
        }
    }

    /// Time of the provider sample (not download, cache access or paint), in
    /// the forecast location's time zone. Include the date for stale reports.
    pub fn sample_local_label(&self) -> Option<String> {
        let local = local_time(self.updated_at, self.utc_offset_seconds)?;
        Some(local.format("%m-%d %H:%M").to_string())
    }

    pub(crate) fn expired(&self, now: i64) -> bool {
        self.updated_at > now.saturating_add(60_000)
            || self.fetched_at > now.saturating_add(60_000)
            || now > self.fetched_at + 2 * HOUR
            || match self.valid_until {
                Some(end) => now >= end,
                None => now > self.updated_at + 2 * HOUR,
            }
    }

    pub(crate) fn expires_at(&self) -> i64 {
        self.valid_until
            .unwrap_or(self.updated_at + 2 * HOUR + 1)
            .min(self.fetched_at + 2 * HOUR + 1)
    }

    pub(crate) fn at(mut self, now: i64) -> Self {
        if local_time(now, self.utc_offset_seconds).map(|time| time.date()) != self.daily_date {
            self.high = None;
            self.low = None;
            self.sunrise = None;
            self.sunset = None;
        }
        self
    }

    pub(crate) fn midnight(&self, now: i64) -> Option<i64> {
        let date = local_time(now, self.utc_offset_seconds)?
            .date()
            .succ_opt()?;
        let utc = date.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis();
        Some(utc - i64::from(self.utc_offset_seconds) * 1000)
    }
}

pub(crate) fn endpoint_url(place: &Place, endpoint: Endpoint) -> url::Url {
    let mut request = url::Url::parse(endpoint.base()).expect("fixed weather URL");
    let latitude = place.latitude;
    let longitude = place.longitude;
    if endpoint == Endpoint::MsnWeather {
        let city = place.name.split(" · ").next().unwrap_or(&place.name);
        request
            .path_segments_mut()
            .expect("fixed HTTPS URL")
            .push(&format!("in-{city}"));
        request
            .query_pairs_mut()
            .append_pair("lat", &latitude.to_string())
            .append_pair("lon", &longitude.to_string());
    } else if matches!(endpoint, Endpoint::Civil | Endpoint::CivilLight) {
        request.set_query(Some(&format!(
            "lon={longitude:.3}&lat={latitude:.3}&unit=metric&output=json&tzshift=0"
        )));
    } else {
        request.set_query(Some(&format!("latitude={latitude}&longitude={longitude}&current=temperature_2m,apparent_temperature,weather_code,relative_humidity_2m,is_day&daily=temperature_2m_max,temperature_2m_min,sunrise,sunset&timezone=auto&forecast_days=1&timeformat=unixtime{}",
            if endpoint == Endpoint::CmaGrapes { "&models=cma_grapes_global" } else { "" })));
    }
    request
}

fn number(raw: &Value, min: f64, max: f64) -> Option<f64> {
    raw.as_f64().filter(|v| (min..=max).contains(v))
}

fn single(raw: &Value) -> &Value {
    match raw.as_array().map(Vec::as_slice) {
        Some([value]) => value,
        _ => &Value::Null,
    }
}

fn timestamp(raw: &Value) -> Option<i64> {
    Some(number(raw, 1.0, MAX_UNIX_SECONDS as f64)?.trunc() as i64 * 1000)
}

fn local_time(utc_ms: i64, utc_offset_seconds: i32) -> Option<NaiveDateTime> {
    let local = utc_ms.checked_add(i64::from(utc_offset_seconds) * 1000)?;
    Some(DateTime::from_timestamp_millis(local)?.naive_utc())
}

fn parse_body(body: &str) -> Result<Value, Error> {
    if body.is_empty() || body.len() > FORECAST_LIMIT {
        return Err(Error::BadResponse);
    }
    let data: Value = serde_json::from_str(body).map_err(|_| Error::BadResponse)?;
    if !data.is_object() || data["error"] == true {
        return Err(Error::BadResponse);
    }
    Ok(data)
}

fn extrema(high: Option<f64>, low: Option<f64>) -> (Option<f64>, Option<f64>) {
    if matches!((high, low), (Some(high), Some(low)) if low > high) {
        (None, None)
    } else {
        (high, low)
    }
}

pub fn parse_open_meteo(
    body: &str,
    place: &Place,
    fetched_at: i64,
    cma: bool,
) -> Result<Forecast, Error> {
    let data = parse_body(body)?;
    let current = &data["current"];
    let units = &data["current_units"];
    let updated_at = timestamp(&current["time"])
        .filter(|_| {
            current["time"].as_f64().is_some_and(|v| v.fract() == 0.0)
                && units["time"] == "unixtime"
        })
        .ok_or(Error::BadResponse)?;
    let temp = number(&current["temperature_2m"], -100.0, 80.0)
        .filter(|_| units["temperature_2m"] == "°C")
        .ok_or(Error::BadResponse)?;
    let utc_offset_seconds = number(&data["utc_offset_seconds"], -50_400.0, 50_400.0)
        .filter(|v| v.fract() == 0.0)
        .ok_or(Error::BadResponse)? as i32;
    let timezone = data["timezone"]
        .as_str()
        .filter(|v| {
            !v.trim().is_empty()
                && v.encode_utf16().count() <= 100
                && !v.chars().any(char::is_control)
        })
        .ok_or(Error::BadResponse)?;
    if updated_at > fetched_at.saturating_add(60_000) || fetched_at > updated_at + 2 * HOUR {
        return Err(Error::InvalidModelTime);
    }
    let date = local_time(updated_at, utc_offset_seconds)
        .ok_or(Error::BadResponse)?
        .date();
    let daily = &data["daily"];
    let daily_units = &data["daily_units"];
    let daily_date = timestamp(single(&daily["time"]))
        .and_then(|time| local_time(time, utc_offset_seconds))
        .map(|time| time.date())
        .filter(|day| *day == date && daily_units["time"] == "unixtime");
    let daily_temp = |key| {
        number(single(&daily[key]), -100.0, 80.0)
            .filter(|_| daily_date.is_some() && daily_units[key] == "°C")
    };
    let (high, low) = extrema(
        daily_temp("temperature_2m_max"),
        daily_temp("temperature_2m_min"),
    );
    let sun = |key| {
        timestamp(single(&daily[key]))
            .and_then(|time| local_time(time, utc_offset_seconds))
            .filter(|time| daily_date == Some(time.date()) && daily_units[key] == "unixtime")
            .map(|time| time.format("%Y-%m-%dT%H:%M").to_string())
    };
    let code = number(&current["weather_code"], 0.0, 99.0)
        .filter(|v| v.fract() == 0.0 && units["weather_code"] == "wmo code")
        .map(|code| code as u8)
        .filter(|code| Icon::from_code(Some(*code)) != Icon::Unknown);
    let is_day = match current["is_day"].as_i64().filter(|_| units["is_day"] == "") {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    };
    Ok(Forecast {
        location: place.name.clone(),
        source: if cma {
            Source::CmaGrapes
        } else {
            Source::OpenMeteo
        },
        kind: "model",
        temp,
        feels_like: number(&current["apparent_temperature"], -120.0, 100.0)
            .filter(|_| units["apparent_temperature"] == "°C"),
        humidity_percent: number(&current["relative_humidity_2m"], 0.0, 100.0)
            .filter(|_| units["relative_humidity_2m"] == "%"),
        code,
        icon: Icon::from_code(code),
        condition_text: None,
        provider: None,
        is_day,
        high,
        low,
        sunrise: sun("sunrise"),
        sunset: sun("sunset"),
        timezone: timezone.to_owned(),
        utc_offset_seconds,
        updated_at,
        fetched_at,
        valid_until: None,
        issued_at: None,
        daily_date,
    })
}

fn seven_timer_run(data: &Value, product: &str, now: i64) -> Result<i64, Error> {
    if data["product"] != product {
        return Err(Error::BadResponse);
    }
    let init = data["init"]
        .as_str()
        .filter(|v| v.len() == 10 && v.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or(Error::InvalidModelTime)?;
    let date =
        NaiveDate::parse_from_str(&init[..8], "%Y%m%d").map_err(|_| Error::InvalidModelTime)?;
    let hour = init[8..].parse().map_err(|_| Error::InvalidModelTime)?;
    let issued_at = date
        .and_hms_opt(hour, 0, 0)
        .ok_or(Error::InvalidModelTime)?
        .and_utc()
        .timestamp_millis();
    if issued_at <= 0 || now < issued_at || now > issued_at + 24 * HOUR {
        return Err(Error::InvalidModelTime);
    }
    Ok(issued_at)
}

fn seven_timer_temp(value: &Value) -> Option<f64> {
    value
        .as_i64()
        .filter(|temp| (-76..=60).contains(temp))
        .map(|temp| temp as f64)
}

fn seven_timer_today(body: &str, now: i64, date: NaiveDate) -> Option<(Option<f64>, Option<f64>)> {
    let data = parse_body(body).ok()?;
    seven_timer_run(&data, "civillight", now).ok()?;
    let date: i64 = date.format("%Y%m%d").to_string().parse().ok()?;
    let mut rows = data["dataseries"]
        .as_array()?
        .iter()
        .filter(|row| row["date"].as_i64() == Some(date));
    let row = rows.next()?;
    if rows.next().is_some() {
        return None;
    }
    let temp = &row["temp2m"];
    Some(extrema(
        seven_timer_temp(&temp["max"]),
        seven_timer_temp(&temp["min"]),
    ))
}

fn seven_timer_code(row: &Value) -> (Option<u8>, Option<bool>) {
    let Some(weather) = row["weather"].as_str() else {
        return (None, None);
    };
    let (kind, day) = if let Some(kind) = weather.strip_suffix("day") {
        (kind, true)
    } else if let Some(kind) = weather.strip_suffix("night") {
        (kind, false)
    } else {
        return (None, None);
    };
    let code = match kind {
        "clear" => Some(0),
        "pcloudy" => Some(1),
        "mcloudy" => Some(2),
        "cloudy" => Some(3),
        "lightrain" => Some(61),
        "rain" => Some(65),
        "oshower" | "ishower" => Some(80),
        "lightsnow" => Some(71),
        "snow" => Some(75),
        "ts" | "tsrain" => Some(95),
        "rainsnow" if row["prec_type"] == "frzr" => Some(66),
        "rainsnow" | "humid" => None,
        _ => return (None, None),
    };
    (code, Some(day))
}

pub fn parse_seven_timer(
    body: &str,
    daily: Option<&str>,
    place: &Place,
    fetched_at: i64,
) -> Result<Forecast, Error> {
    let data = parse_body(body)?;
    let issued_at = seven_timer_run(&data, "civil", fetched_at)?;
    let slot = (fetched_at - issued_at) / SEVEN_TIMER_SLOT;
    if slot == 0 {
        return Err(Error::InvalidModelTime);
    }
    let mut rows = data["dataseries"]
        .as_array()
        .ok_or(Error::BadResponse)?
        .iter()
        .filter(|row| row["timepoint"].as_i64() == Some(slot * 3));
    let row = rows.next().ok_or(Error::InvalidModelTime)?;
    if rows.next().is_some() {
        return Err(Error::BadResponse);
    }
    let temp = seven_timer_temp(&row["temp2m"]).ok_or(Error::BadResponse)?;
    let date = local_time(fetched_at, CHINA_OFFSET)
        .ok_or(Error::BadResponse)?
        .date();
    let (high, low) = daily
        .and_then(|body| seven_timer_today(body, fetched_at, date))
        .unwrap_or_default();
    let (code, is_day) = seven_timer_code(row);
    let humidity_percent = number(&row["rh2m"], 0.0, 100.0).or_else(|| {
        row["rh2m"]
            .as_str()?
            .strip_suffix('%')?
            .parse::<f64>()
            .ok()
            .filter(|v| (0.0..=100.0).contains(v))
    });
    let updated_at = issued_at + slot * SEVEN_TIMER_SLOT;
    Ok(Forecast {
        location: place.name.clone(),
        source: Source::SevenTimer,
        kind: "model",
        temp,
        feels_like: None,
        humidity_percent,
        code,
        icon: Icon::from_code(code),
        condition_text: None,
        provider: None,
        is_day,
        high,
        low,
        sunrise: None,
        sunset: None,
        timezone: "Asia/Shanghai".to_owned(),
        utc_offset_seconds: CHINA_OFFSET,
        fetched_at,
        updated_at,
        valid_until: Some(updated_at + SEVEN_TIMER_SLOT),
        issued_at: Some(issued_at),
        daily_date: Some(date),
    })
}
