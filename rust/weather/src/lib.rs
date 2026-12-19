mod cache;
mod forecast;
mod location;
#[cfg(test)]
mod tests;
mod transport;

use std::{
    fmt,
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;

pub use forecast::{Forecast, Icon, Source, parse_open_meteo, parse_seven_timer};
use forecast::{HOUR, endpoint_url};
pub use location::{Place, search_offline};
use transport::{DirectHttps, Endpoint, Transport};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidPlace,
    InvalidQuery,
    UnsupportedPlatform,
    Timeout,
    NameResolution,
    Connection,
    SecureConnection,
    Transfer,
    DnsRecovery,
    Http(u16),
    BadResponse,
    InvalidModelTime,
    CacheRead,
    InvalidCache,
    CacheWrite,
}

impl Error {
    fn is_transport(self) -> bool {
        matches!(
            self,
            Self::Timeout
                | Self::NameResolution
                | Self::Connection
                | Self::SecureConnection
                | Self::Transfer
                | Self::DnsRecovery
        )
    }

    fn retry_model(self) -> bool {
        matches!(
            self,
            Self::Http(400 | 422) | Self::BadResponse | Self::InvalidModelTime
        )
    }
}

impl fmt::Display for Error {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidPlace => "invalid city or coordinates",
            Self::InvalidQuery => {
                "city query must contain 2–80 UTF-16 code units and no control characters"
            }
            Self::UnsupportedPlatform => "live weather transport requires Windows",
            Self::Timeout => "HTTPS timeout",
            Self::NameResolution => "DNS resolution failed",
            Self::Connection => "HTTPS connection failed",
            Self::SecureConnection => "TLS verification or negotiation failed",
            Self::Transfer => "HTTPS transfer failed",
            Self::DnsRecovery => "public DNS recovery failed",
            Self::Http(status) => return write!(output, "HTTP {status}"),
            Self::BadResponse => "invalid response data",
            Self::InvalidModelTime => "invalid or expired model time",
            Self::CacheRead => "weather cache could not be read",
            Self::InvalidCache => "weather cache contains invalid data",
            Self::CacheWrite => "weather cache could not be saved",
        };
        output.write_str(message)
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Fresh,
    Aged,
    Cached,
    Expired,
    Unavailable,
}

impl State {
    pub fn ready(self) -> bool {
        matches!(self, Self::Fresh | Self::Aged | Self::Cached)
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    pub state: State,
    pub ready: bool,
    pub stale: bool,
    pub forecast: Option<Forecast>,
    pub expires_at: Option<i64>,
    pub next_refresh_at: Option<i64>,
    pub attempts: Vec<Attempt>,
    pub cache_error: Option<String>,
}

impl Reading {
    pub fn status_label(&self) -> &'static str {
        match self.state {
            State::Fresh => "刚更新",
            State::Aged => "刚取回的较早样本",
            State::Cached => "来自本机缓存",
            State::Expired => "缓存已过期",
            State::Unavailable => "暂无天气数据",
        }
    }

    /// Projection used by the Windows sidebar and its solar scene. Do not use
    /// cache/fetch time in place of the provider's actual observation or slot.
    pub fn sidebar_payload(&self, place: &Place) -> serde_json::Value {
        let sample = self.forecast.as_ref();
        let code = sample.and_then(|s| {
            s.code.or(match s.icon {
                Icon::Clear => Some(0),
                Icon::PartlyCloudy => Some(1),
                Icon::Cloudy => Some(2),
                Icon::Overcast => Some(3),
                Icon::Fog => Some(45),
                Icon::Rain => Some(61),
                Icon::Snow => Some(71),
                Icon::Showers => Some(80),
                Icon::Thunderstorm => Some(95),
                Icon::Unknown => None,
            })
        });
        serde_json::json!({
            "ready": self.ready, "stale": self.stale, "expired": self.state == State::Expired,
            "location": place.name(),
            "temp":sample.map(|s| s.temp), "high":sample.and_then(|s| s.high),
            "low":sample.and_then(|s| s.low), "feelsLike":sample.and_then(|s| s.feels_like),
            "code":code, "isDay":sample.and_then(|s| s.is_day),
            "condition":sample.and_then(|s| s.condition_text.as_deref()),
            "source":sample.map(Forecast::source_label), "kind":sample.map(|s| s.kind),
            "updatedAt":sample.map(|s| s.updated_at), "validUntil":sample.and_then(|s| s.valid_until),
            "utcOffsetSeconds":sample.map(|s| s.utc_offset_seconds),
            "sunrise":sample.and_then(|s| s.sunrise.as_deref()),
            "sunset":sample.and_then(|s| s.sunset.as_deref()),
            "reason":if self.ready { "" } else { self.status_label() },
        })
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attempt {
    endpoint: Endpoint,
    route: Route,
    elapsed_ms: u128,
    outcome: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Route {
    Https,
    DnsRecovery,
}

/// The desktop should call `refresh` and `search` on a background worker.
#[derive(Default)]
pub struct WeatherClient;

impl WeatherClient {
    pub fn search(&self, query: &str, include_online: bool) -> Result<Vec<Place>, Error> {
        location::search(&DirectHttps, query, include_online)
    }

    pub fn refresh(&self, place: &Place, cache: &Path) -> Reading {
        refresh(&DirectHttps, place, cache, now_ms)
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

/// A cache-only read reports its origin and expiry explicitly and performs no request.
pub fn read_cached(place: &Place, cache: &Path) -> Reading {
    cached(place, cache, now_ms(), None, Vec::new())
}

fn cached(
    place: &Place,
    cache: &Path,
    now: i64,
    next_refresh_at: Option<i64>,
    attempts: Vec<Attempt>,
) -> Reading {
    let (forecast, cache_error) = match cache::load(cache, place) {
        Ok(sample) => (sample, None),
        Err(error) => (None, Some(error.to_string())),
    };
    let state = match &forecast {
        Some(sample) if sample.expired(now) => State::Expired,
        Some(_) => State::Cached,
        None => State::Unavailable,
    };
    let expires_at = forecast.as_ref().map(Forecast::expires_at);
    Reading {
        state,
        ready: state.ready(),
        stale: forecast.is_some(),
        forecast: forecast.map(|sample| sample.at(now)),
        expires_at,
        next_refresh_at,
        attempts,
        cache_error,
    }
}

struct Collector<'a, T, C> {
    transport: &'a T,
    place: &'a Place,
    clock: C,
    attempts: Vec<Attempt>,
}

impl<T: Transport, C: Fn() -> i64> Collector<'_, T, C> {
    fn download(&mut self, endpoint: Endpoint, route: Route) -> Result<String, Error> {
        let url = endpoint_url(self.place, endpoint);
        let start = Instant::now();
        let result = match route {
            Route::Https => self.transport.direct(endpoint, &url),
            Route::DnsRecovery => self.transport.recover(endpoint, &url),
        };
        self.attempts.push(Attempt {
            endpoint,
            route,
            elapsed_ms: start.elapsed().as_millis(),
            outcome: result
                .as_ref()
                .map_or_else(ToString::to_string, |_| "received".to_owned()),
        });
        result
    }

    fn parse_result(&mut self, result: Result<Forecast, Error>) -> Result<Forecast, Error> {
        if let Err(error) = result {
            self.attempts
                .last_mut()
                .expect("response attempt exists")
                .outcome = error.to_string();
        }
        result
    }

    fn standard_download(&mut self, endpoint: Endpoint) -> Result<String, Error> {
        self.download(endpoint, Route::Https).or_else(|error| {
            if error.is_transport() {
                self.download(endpoint, Route::DnsRecovery)
            } else {
                Err(error)
            }
        })
    }

    fn model(
        &mut self,
        endpoint: Endpoint,
        route: Option<Route>,
    ) -> Result<(Forecast, cache::Record), Error> {
        let body = match route {
            Some(route) => self.download(endpoint, route),
            None => self.standard_download(endpoint),
        }?;
        let sample = parse_open_meteo(
            &body,
            self.place,
            (self.clock)(),
            endpoint == Endpoint::CmaGrapes,
        );
        let sample = self.parse_result(sample)?;
        let record = cache::Record::new(&sample, body, None);
        Ok((sample, record))
    }

    fn open_meteo(&mut self, route: Option<Route>) -> Result<(Forecast, cache::Record), Error> {
        self.model(Endpoint::CmaGrapes, route).or_else(|error| {
            if error.retry_model() {
                self.model(Endpoint::OpenMeteo, route)
            } else {
                Err(error)
            }
        })
    }

    fn seven_timer(&mut self) -> Result<(Forecast, cache::Record), Error> {
        let body = self.standard_download(Endpoint::Civil)?;
        let sample = parse_seven_timer(&body, None, self.place, (self.clock)());
        self.parse_result(sample)?;
        let daily = self.standard_download(Endpoint::CivilLight).ok();
        let sample = parse_seven_timer(&body, daily.as_deref(), self.place, (self.clock)())?;
        let record = cache::Record::new(&sample, body, daily);
        Ok((sample, record))
    }

    fn forecast(&mut self) -> Result<(Forecast, cache::Record), Error> {
        if !self.place.uses_china_weather() {
            return self.open_meteo(None);
        }
        if let Ok(report) = self
            .download(Endpoint::MsnWeather, Route::Https)
            .and_then(|page| {
                let result = forecast::msn::from_page(&page, self.place, (self.clock)());
                if let Err(error) = &result {
                    self.attempts
                        .last_mut()
                        .expect("MSN request was recorded")
                        .outcome = error.to_string();
                }
                result
            })
        {
            return Ok(report);
        }
        self.open_meteo(Some(Route::Https)).or_else(|primary| {
            self.seven_timer().or_else(|alternate| {
                if primary.is_transport() {
                    self.open_meteo(Some(Route::DnsRecovery))
                } else {
                    Err(alternate)
                }
            })
        })
    }
}

fn refresh(
    transport: &impl Transport,
    place: &Place,
    directory: &Path,
    clock: impl Fn() -> i64,
) -> Reading {
    let mut collector = Collector {
        transport,
        place,
        clock: &clock,
        attempts: Vec::new(),
    };
    let Ok((sample, record)) = collector.forecast() else {
        let now = clock();
        return cached(
            place,
            directory,
            now,
            Some(now + 60_000),
            collector.attempts,
        );
    };
    let now = clock();
    let state = if sample.expired(now) {
        State::Expired
    } else if sample.valid_until.is_none() && now > sample.updated_at + HOUR / 2 {
        State::Aged
    } else {
        State::Fresh
    };
    let expires_at = sample.expires_at();
    let next_refresh_at = if state == State::Expired {
        now + 60_000
    } else {
        (now + 15 * 60_000)
            .min(expires_at)
            .min(sample.midnight(now).unwrap_or(i64::MAX))
    };
    let cache_error = if state == State::Expired {
        None
    } else {
        cache::store(directory, place, &record)
            .err()
            .map(|error| error.to_string())
    };
    Reading {
        state,
        ready: state.ready(),
        stale: state != State::Fresh,
        forecast: Some(sample.at(now)),
        expires_at: Some(expires_at),
        next_refresh_at: Some(next_refresh_at),
        attempts: collector.attempts,
        cache_error,
    }
}
