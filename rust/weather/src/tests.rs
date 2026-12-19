use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fs,
};

use super::*;

const REAL_CMA: &str = include_str!("../validation/fixtures/nanchang-open-meteo.json");
const HOURLY: &str = include_str!("../validation/fixtures/nanchang-seven-timer-civil.json");
const DAILY: &str = include_str!("../validation/fixtures/nanchang-seven-timer-daily.json");
const LIVE_ALTERNATE: &str =
    include_str!("../validation/fixtures/nanchang-seven-timer-current.json");
const CAPTURED_AT: i64 = 1_795_249_881_850;
const SLOT_AT: i64 = 1_795_248_987_213;
const SLOT_END: i64 = 1_795_251_600_000;
const MIDNIGHT: i64 = 1_795_276_800_000;

fn nanchang() -> Place {
    search_offline("南昌")
        .unwrap()
        .into_iter()
        .find(|p| p.geoname_id() == Some(1_800_163))
        .unwrap()
}

// Only the public weather fields used by the desktop, with an unrelated state marker.
const MSN_PAGE: &str = r#"<html><script type='application/json' id='redux-data'>{
    "WeatherData":{"_@STATE@_":{"fallbackedLocation":false,
    "profile":{"unrelated":"do-not-cache-profile"},
    "provider":{"name":"中国天气网"},
    "currentCondition":{"unitsRaw":{"temperature":"°C"},"locationRaw":{"latitude":"28.68396","longitude":"115.85306"},
      "currentRaw":{"temp":12,"feels":10,"rh":63,"cap":"晴朗","daytime":"n","created":"2026-11-24T19:42:48+08:00"}},
    "forecast":[{"highTemp":99,"lowTemp":77,"almanac":{"valid":"2026-11-23T00:00:00+08:00"}},
      {"highTemp":16,"lowTemp":8,"almanac":{"valid":"2026-11-24T00:00:00+08:00","sunrise":"2026-11-24T06:46:00+08:00","sunset":"2026-11-24T17:21:00+08:00"}}]}}
    }</script></html>"#;

#[test]
fn msn_is_first_and_its_current_local_day_survives_a_cache_only_restart() {
    let place = nanchang();
    let now = chrono::DateTime::parse_from_rfc3339("2026-11-24T19:45:00+08:00")
        .unwrap()
        .timestamp_millis();
    let route = Script::new([(Route::Https, Endpoint::MsnWeather, Ok(MSN_PAGE))]);
    let dir = tempfile::tempdir().unwrap();
    let reading = refresh(&route, &place, dir.path(), || now);
    route.done();
    assert_eq!(reading.state, State::Fresh);
    let sample = reading.forecast.unwrap();
    assert_eq!(sample.source, Source::MsnWeather);
    assert_eq!(
        (sample.temp, sample.high, sample.low),
        (12., Some(16.), Some(8.))
    );
    assert_eq!((sample.icon, sample.is_day), (Icon::Clear, Some(false)));
    assert_eq!(sample.condition_text.as_deref(), Some("晴朗"));
    assert_eq!(sample.provider.as_deref(), Some("中国天气网"));
    assert_eq!(sample.sunset.as_deref(), Some("2026-11-24T17:21"));
    let stored = cache::load(dir.path(), &place).unwrap().unwrap();
    assert_eq!(stored.updated_at, sample.updated_at);
    for forecast in [&sample, &stored] {
        assert_eq!(forecast.source_label(), "微软天气 · 中国天气网");
        assert_eq!(forecast.sample_local_label().as_deref(), Some("11-24 19:42"));
    }
    let expired = cached(&place, dir.path(), now + 2 * HOUR, None, vec![]);
    assert_eq!(expired.forecast.unwrap().sample_local_label().as_deref(), Some("11-24 19:42"));
    assert_ne!(sample.updated_at, sample.fetched_at);
    let data = fs::read_to_string(dir.path().join("forecast-28.68396-115.85306.json")).unwrap();
    assert!(!data.contains("do-not-cache-profile"));
    assert_eq!(
        cached(&place, dir.path(), now + 1000, None, vec![]).state,
        State::Cached
    );
    assert_eq!(
        cached(&place, dir.path(), now + 2 * HOUR, None, vec![]).state,
        State::Expired
    );
    for (from, to) in [
        ("115.85306", "116.4"),
        ("°C", "°F"),
        ("19:42:48", "12:42:48"),
        ("19:42:48", "23:42:48"),
        ("Location\":false", "Location\":true"),
    ] {
        assert!(
            forecast::msn::from_page(&MSN_PAGE.replace(from, to), &place, now).is_err(),
            "{from}"
        );
    }
}

type Reply = (Route, Endpoint, Result<&'static str, Error>);

struct Script(RefCell<VecDeque<Reply>>);

impl Script {
    fn new(replies: impl IntoIterator<Item = Reply>) -> Self {
        Self(RefCell::new(replies.into_iter().collect()))
    }

    fn request(&self, route: Route, endpoint: Endpoint, url: &url::Url) -> Result<String, Error> {
        let (expected_route, expected_endpoint, body) =
            self.0.borrow_mut().pop_front().expect("unexpected request");
        assert_eq!((route, endpoint), (expected_route, expected_endpoint));
        assert_eq!(url.scheme(), "https");
        assert!(url.as_str().starts_with(endpoint.base()));
        if url.path() == "/v1/forecast" {
            assert!(
                url.query_pairs().any(
                    |(name, value)| name == "current" && value.contains("relative_humidity_2m")
                )
            );
        }
        body.map(str::to_owned)
    }

    fn done(&self) {
        assert!(self.0.borrow().is_empty());
    }
}

impl Transport for Script {
    fn direct(&self, endpoint: Endpoint, url: &url::Url) -> Result<String, Error> {
        self.request(Route::Https, endpoint, url)
    }
    fn recover(&self, endpoint: Endpoint, url: &url::Url) -> Result<String, Error> {
        self.request(Route::DnsRecovery, endpoint, url)
    }
}

#[test]
fn offline_catalog_preserves_real_city_identity_and_queries_before_network() {
    let offline = Script::new([]);
    let place = nanchang();
    assert_eq!(place.name(), "南昌市 · 江西 · 中国");
    assert_eq!(place.coordinates(), (28.68396, 115.85306));
    assert_eq!(
        location::search(&offline, " 南昌市 ", false).unwrap(),
        vec![place.clone()]
    );
    assert_eq!(search_offline("NANCHANG").unwrap(), vec![place]);
    assert_eq!(search_offline("南\n昌"), Err(Error::InvalidQuery));
    assert!(Place::new("Bad", f64::NAN, 115.0).is_err());
}

#[test]
fn online_geocoding_distinguishes_residential_places_and_deduplicates() {
    let body = r#"{"results":[
        {"id":1800163,"name":"南昌市","admin1":"江西","country":"中国","latitude":28.68396,"longitude":115.85306},
        {"id":1234,"name":"南昌","admin3":"另一城市","country":"中国","latitude":28.3,"longitude":116.9,"feature_code":"PPL"},
        {"id":2,"name":"Invalid","latitude":999,"longitude":0}] }"#;
    let online = Script::new([(Route::Https, Endpoint::Geocoding, Ok(body))]);
    let places = location::search(&online, "南昌", true).unwrap();
    assert_eq!(places.len(), 2);
    assert_eq!(places[1].name(), "南昌（居民点） · 另一城市 · 中国");
    online.done();
}

#[test]
fn cma_capture_retains_distinct_data_and_fetch_times_and_nullable_fields() {
    let place = nanchang();
    let sample = parse_open_meteo(REAL_CMA, &place, CAPTURED_AT, true).unwrap();
    assert_eq!(sample.source, Source::CmaGrapes);
    assert_eq!(sample.temp, 14.6);
    assert_eq!((sample.high, sample.low), (Some(16.2), Some(8.5)));
    assert_eq!(sample.sunrise.as_deref(), Some("2026-11-21T06:43"));
    assert_eq!(sample.sunset.as_deref(), Some("2026-11-21T17:20"));
    assert_eq!(sample.timezone, "Asia/Shanghai");
    assert_eq!(sample.icon, Icon::Clear);
    assert_eq!(sample.humidity_percent, None);
    assert_eq!(sample.updated_at, 1_795_249_800_000);
    assert_eq!(sample.fetched_at, CAPTURED_AT);

    let old = parse_open_meteo(REAL_CMA, &place, CAPTURED_AT + 3 * HOUR, true);
    assert!(matches!(old, Err(Error::InvalidModelTime)));
    let future = parse_open_meteo(REAL_CMA, &place, CAPTURED_AT - 10 * 60_000, true);
    assert!(matches!(future, Err(Error::InvalidModelTime)));
    let units = parse_open_meteo(&REAL_CMA.replace("°C", "°F"), &place, CAPTURED_AT, true);
    assert!(matches!(units, Err(Error::BadResponse)));
}

#[test]
fn model_humidity_is_validated_and_unknown_code_has_no_clear_icon() {
    let mut value: serde_json::Value = serde_json::from_str(REAL_CMA).unwrap();
    value["current"]["relative_humidity_2m"] = 81.into();
    value["current"]["weather_code"] = 10.into();
    value["current"]["is_day"] = 0.into();
    value["current_units"]["is_day"] = "".into();
    value["current_units"]["relative_humidity_2m"] = "%".into();
    let parse = |value: &serde_json::Value| {
        parse_open_meteo(&value.to_string(), &nanchang(), CAPTURED_AT, false).unwrap()
    };
    let sample = parse(&value);
    assert_eq!(sample.humidity_percent, Some(81.0));
    assert_eq!(
        (sample.code, sample.icon, sample.is_day),
        (None, Icon::Unknown, Some(false))
    );
    value["current_units"]["relative_humidity_2m"] = "ratio".into();
    assert_eq!(parse(&value).humidity_percent, None);
    value["current"]["relative_humidity_2m"] = 101.into();
    value["current_units"]["relative_humidity_2m"] = "%".into();
    assert_eq!(parse(&value).humidity_percent, None);
}

#[test]
fn timed_out_mainland_primary_uses_independent_slot_and_explicit_cache_on_restart() {
    use Endpoint::*;
    use Route::*;
    let directory = tempfile::tempdir().unwrap();
    let weather = Script::new([
        (Https, MsnWeather, Err(Error::Timeout)),
        (Https, CmaGrapes, Err(Error::Timeout)),
        (Https, Civil, Ok(HOURLY)),
        (Https, CivilLight, Ok(DAILY)),
    ]);
    let place = nanchang();
    let result = refresh(&weather, &place, directory.path(), || SLOT_AT);
    weather.done();
    assert_eq!(result.state, State::Fresh);
    let sample = result.forecast.unwrap();
    assert_eq!(sample.source, Source::SevenTimer);
    assert_eq!(
        (sample.temp, sample.high, sample.low),
        (16.0, Some(16.0), Some(10.0))
    );
    assert_eq!(sample.updated_at, 1_795_240_800_000);
    assert_eq!(sample.valid_until, Some(SLOT_END));
    assert_eq!(
        (sample.feels_like, sample.sunrise, sample.sunset),
        (None, None, None)
    );

    let offline = Script::new([
        (Https, MsnWeather, Err(Error::NameResolution)),
        (Https, CmaGrapes, Err(Error::NameResolution)),
        (Https, Civil, Err(Error::NameResolution)),
        (DnsRecovery, Civil, Err(Error::DnsRecovery)),
        (DnsRecovery, CmaGrapes, Err(Error::DnsRecovery)),
    ]);
    let result = refresh(&offline, &place, directory.path(), || SLOT_AT + 60_000);
    offline.done();
    assert_eq!(result.state, State::Cached);
    assert!(result.ready && result.stale);
    assert_eq!(result.forecast.unwrap().fetched_at, SLOT_AT);
    let result = cached(&place, directory.path(), SLOT_END, None, vec![]);
    assert_eq!(result.state, State::Expired);
    assert!(result.stale && !result.ready);
    assert_eq!(result.expires_at, Some(SLOT_END));
}

#[test]
fn unavailable_daily_does_not_erase_interval_or_use_yesterdays_range_after_midnight() {
    use Endpoint::*;
    use Route::*;
    let place = nanchang();
    let cache = tempfile::tempdir().unwrap();
    let alternate = Script::new([
        (Https, MsnWeather, Err(Error::Http(503))),
        (Https, CmaGrapes, Err(Error::Http(503))),
        (Https, Civil, Ok(HOURLY)),
        (Https, CivilLight, Err(Error::Http(429))),
    ]);
    let result = refresh(&alternate, &place, cache.path(), || SLOT_AT);
    alternate.done();
    let sample = result.forecast.unwrap();
    assert_eq!((sample.temp, sample.high, sample.low), (16.0, None, None));

    let after_midnight = parse_seven_timer(HOURLY, Some(DAILY), &place, MIDNIGHT).unwrap();
    assert_eq!(
        (after_midnight.high, after_midnight.low),
        (Some(15.0), Some(8.0))
    );
    let just_before = parse_seven_timer(HOURLY, Some(DAILY), &place, MIDNIGHT - 1000).unwrap();
    assert_eq!(just_before.high, Some(16.0));
    assert_eq!(just_before.at(MIDNIGHT).high, None);
}

#[test]
fn seven_timer_validates_humidity_without_turning_humid_into_fog() {
    let actual: serde_json::Value = serde_json::from_str(LIVE_ALTERNATE).unwrap();
    let fresh = parse_seven_timer(
        &actual["civil"].to_string(),
        Some(&actual["daily"].to_string()),
        &nanchang(),
        actual["fetchedAt"].as_i64().unwrap(),
    )
    .unwrap();
    assert_eq!(
        (fresh.humidity_percent, fresh.icon, fresh.is_day),
        (Some(34.0), Icon::Clear, Some(true))
    );
    let raw = HOURLY.replace(
        "\"temp2m\":16,\"weather\":\"clearday\"",
        "\"temp2m\":16,\"rh2m\":\"92%\",\"weather\":\"humidday\"",
    );
    let sample = parse_seven_timer(&raw, Some(DAILY), &nanchang(), SLOT_AT).unwrap();
    assert_eq!(
        (
            sample.icon,
            sample.code,
            sample.humidity_percent,
            sample.is_day
        ),
        (Icon::Unknown, None, Some(92.0), Some(true))
    );
    let invalid = raw.replace("92%", "-9999%");
    assert_eq!(
        parse_seven_timer(&invalid, None, &nanchang(), SLOT_AT)
            .unwrap()
            .humidity_percent,
        None
    );
    let duplicate = HOURLY.replace("\"timepoint\":3", "\"timepoint\":6");
    assert!(matches!(
        parse_seven_timer(&duplicate, None, &nanchang(), SLOT_AT),
        Err(Error::BadResponse)
    ));
}

#[test]
fn model_error_allows_same_host_general_but_rate_limit_does_not() {
    use Endpoint::*;
    use Route::*;
    let scope = tempfile::tempdir().unwrap();
    let general = Script::new([
        (Https, MsnWeather, Err(Error::BadResponse)),
        (Https, CmaGrapes, Err(Error::Http(400))),
        (Https, OpenMeteo, Ok(REAL_CMA)),
    ]);
    let result = refresh(&general, &nanchang(), scope.path(), || CAPTURED_AT);
    general.done();
    assert_eq!(result.forecast.unwrap().source, Source::OpenMeteo);
    let next = Script::new([
        (Https, MsnWeather, Err(Error::Http(429))),
        (Https, CmaGrapes, Err(Error::Http(429))),
        (Https, Civil, Err(Error::Http(503))),
    ]);
    assert_eq!(
        refresh(&next, &nanchang(), scope.path(), || CAPTURED_AT + 10).state,
        State::Cached
    );
    next.done();
}

#[test]
fn dns_recovery_for_mainland_primary_is_last_after_transport_failure() {
    use Endpoint::*;
    use Route::*;
    let scope = tempfile::tempdir().unwrap();
    let request = Script::new([
        (Https, MsnWeather, Err(Error::NameResolution)),
        (Https, CmaGrapes, Err(Error::NameResolution)),
        (Https, Civil, Err(Error::Connection)),
        (DnsRecovery, Civil, Err(Error::DnsRecovery)),
        (DnsRecovery, CmaGrapes, Ok(REAL_CMA)),
    ]);
    let sample = refresh(&request, &nanchang(), scope.path(), || CAPTURED_AT)
        .forecast
        .unwrap();
    assert_eq!(sample.source, Source::CmaGrapes);
    request.done();
}

#[test]
fn failure_preserves_cache_bytes_and_city_switch_does_not_inherit_sample() {
    let scope = tempfile::tempdir().unwrap();
    let nanchang = nanchang();
    let success = Script::new([
        (Route::Https, Endpoint::MsnWeather, Err(Error::BadResponse)),
        (Route::Https, Endpoint::CmaGrapes, Ok(REAL_CMA)),
    ]);
    let now = Cell::new(CAPTURED_AT);
    let reading = refresh(&success, &nanchang, scope.path(), || now.get());
    assert_eq!(reading.state, State::Fresh);
    let raw = fs::read_dir(scope.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "json"))
        .unwrap();
    let original = fs::read(&raw).unwrap();
    let late = cache::Record::new(
        &parse_open_meteo(REAL_CMA, &nanchang, CAPTURED_AT - 1, true).unwrap(),
        REAL_CMA.to_owned(),
        None,
    );
    cache::store(scope.path(), &nanchang, &late).unwrap();
    assert_eq!(fs::read(&raw).unwrap(), original);
    let london = Place::new("London · United Kingdom", 51.5, -0.12).unwrap();
    let fail = Script::new([(Route::Https, Endpoint::CmaGrapes, Err(Error::Http(503)))]);
    let reading = refresh(&fail, &london, scope.path(), || now.get());
    assert_eq!(reading.state, State::Unavailable);
    assert!(reading.forecast.is_none());
    assert_eq!(fs::read(&raw).unwrap(), original);
    fail.done();
    now.set(CAPTURED_AT + 60_000);
    let recovered = Script::new([
        (Route::Https, Endpoint::MsnWeather, Err(Error::BadResponse)),
        (Route::Https, Endpoint::CmaGrapes, Ok(REAL_CMA)),
    ]);
    let reading = refresh(&recovered, &nanchang, scope.path(), || now.get());
    assert_eq!(reading.state, State::Fresh);
    assert_eq!(reading.forecast.unwrap().fetched_at, now.get());
    assert_ne!(fs::read(&raw).unwrap(), original);
    recovered.done();
    now.set(CAPTURED_AT + 3 * HOUR);
    assert_eq!(
        cached(&nanchang, scope.path(), now.get(), None, vec![]).state,
        State::Expired
    );
}

/// The Chromium test consumes this verified trace instead of inventing a
/// separate JavaScript weather payload. No live transport or host settings.
#[test]
fn sidebar_fixture_tracks_msn_outage_slot_and_distinct_place() {
    use Endpoint::*;
    use Route::*;
    let place = nanchang();
    let dir = tempfile::tempdir().unwrap();
    let now = chrono::DateTime::parse_from_rfc3339("2026-11-24T19:45:00+08:00")
        .unwrap()
        .timestamp_millis();
    let online = Script::new([(Https, MsnWeather, Ok(MSN_PAGE))]);
    let report = refresh(&online, &place, dir.path(), || now);
    online.done();
    let fresh = report.sidebar_payload(&place);
    let outage = Script::new([
        (Https, MsnWeather, Err(Error::Timeout)),
        (Https, CmaGrapes, Err(Error::Timeout)),
        (Https, Civil, Err(Error::Connection)),
        (DnsRecovery, Civil, Err(Error::DnsRecovery)),
        (DnsRecovery, CmaGrapes, Err(Error::DnsRecovery)),
    ]);
    let saved = refresh(&outage, &place, dir.path(), || now + 60_000).sidebar_payload(&place);
    outage.done();
    let expired = cached(&place, dir.path(), now + 2 * HOUR, None, vec![]).sidebar_payload(&place);
    assert_eq!(fresh["temp"], 12.);
    assert_eq!(fresh["source"], "微软天气 · 中国天气网");
    assert_eq!(fresh["kind"], "observation");
    assert_eq!(fresh["updatedAt"], now - 132_000);
    assert_eq!(fresh["utcOffsetSeconds"], 28800);
    assert!(fresh["validUntil"].is_null());
    assert_eq!(fresh["sunrise"], "2026-11-24T06:46");
    assert_eq!(fresh["sunset"], "2026-11-24T17:21");
    assert!(fresh["ready"] == true && fresh["stale"] == false);
    assert!(saved["ready"] == true && saved["stale"] == true);
    assert!(expired["ready"] == false && expired["reason"] == "缓存已过期");
    for item in [&saved, &expired] {
        for key in ["updatedAt", "source", "condition", "feelsLike"] {
            assert_eq!(&item[key], &fresh[key], "{key}");
        }
    }
    let other = Place::new(place.name(), 28.3, 116.9).unwrap();
    let absent = cached(&other, dir.path(), now, None, vec![]).sidebar_payload(&other);
    assert!(absent["ready"] == false && absent["temp"].is_null() && absent["source"].is_null());
    let slot_script = Script::new([
        (Https, MsnWeather, Err(Error::Timeout)),
        (Https, CmaGrapes, Err(Error::Timeout)),
        (Https, Civil, Ok(HOURLY)),
        (Https, CivilLight, Ok(DAILY)),
    ]);
    let separate = tempfile::tempdir().unwrap();
    let slot = refresh(&slot_script, &place, separate.path(), || SLOT_AT).sidebar_payload(&place);
    slot_script.done();
    assert_eq!(slot["validUntil"], SLOT_END);
    assert_eq!(slot["kind"], "model");
    let siblings = Script::new([(Https, Geocoding, Ok(r#"{"results":[
        {"id":1234,"name":"南昌","admin3":"示例县","country":"中国","latitude":28.3,"longitude":116.9,"feature_code":"PPL"}
    ]}"#))]);
    let matches = location::search(&siblings, "南昌", true).unwrap();
    siblings.done();
    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0].coordinates(), place.coordinates());
    assert_eq!(matches[1].coordinates(), other.coordinates());
    println!(
        "WEATHER_CARD_FIXTURE={}",
        serde_json::json!({
            "msn":fresh,"outage":saved,"expired":expired,"other":absent,"slot":slot,"matches":matches
        })
    );
}
