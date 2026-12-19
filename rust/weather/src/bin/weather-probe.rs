use std::{
    env,
    io::{self, Read},
    path::Path,
    process::ExitCode,
    time::Instant,
};

use prismglass_weather::{
    Forecast, Place, WeatherClient, now_ms, parse_open_meteo, parse_seven_timer, read_cached,
    search_offline,
};
use serde::Deserialize;
use serde_json::{Value, json};

const USAGE: &str = "weather-probe search <city> [--online]\nweather-probe forecast <city> <cache-directory>\nweather-probe cache <catalog-city> <cache-directory>\nweather-probe replay < <case.json>";

fn one_city(mut cities: Vec<Place>) -> Result<Place, String> {
    if cities.len() == 1 {
        return Ok(cities.pop().expect("one match"));
    }
    if cities.is_empty() {
        return Err("city not found".to_owned());
    }
    Err(format!(
        "ambiguous city matches {}",
        serde_json::to_string(&cities).expect("serializable cities")
    ))
}

fn run(args: &[String]) -> Result<ExitCode, Box<dyn std::error::Error>> {
    match args.first().map(String::as_str) {
        Some("search") if args.len() == 2 || args.len() == 3 && args[2] == "--online" => {
            let started = Instant::now();
            let results = WeatherClient.search(&args[1], args.len() == 3)?;
            println!(
                "{}",
                json!({"checkedAt": now_ms(), "elapsedMs": started.elapsed().as_millis(), "results": results})
            );
            Ok(ExitCode::SUCCESS)
        }
        Some(command @ ("forecast" | "cache")) if args.len() == 3 => {
            let started = Instant::now();
            let query = &args[1];
            let cached = command == "cache";
            let client = if cached { None } else { Some(WeatherClient) };
            let place = one_city(match &client {
                Some(client) => client.search(query, false)?,
                None => search_offline(query)?,
            })?;
            let search_ms = started.elapsed().as_millis();
            let forecast_started = Instant::now();
            let directory = Path::new(&args[2]);
            let reading = match client {
                Some(client) => client.refresh(&place, directory),
                None => read_cached(&place, directory),
            };
            let ready = reading.ready;
            println!(
                "{}",
                json!({
                    "checkedAt": now_ms(), "mode": command, "query": query, "city": place,
                    "citySearchMs": search_ms, "forecastMs": forecast_started.elapsed().as_millis(), "reading": reading
                })
            );
            Ok(ExitCode::from(u8::from(!ready)))
        }
        Some("replay") if args.len() == 1 => {
            let mut body = String::new();
            io::stdin().take(524_289).read_to_string(&mut body)?;
            let output = replay(&body).unwrap_or_else(|| json!({"rejected": true}));
            println!("{output}");
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(USAGE.into()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Case<'a> {
    provider: &'a str,
    fetched_at: i64,
    body: String,
    daily: Option<String>,
}

fn replay(json: &str) -> Option<Value> {
    if json.len() > 524_288 {
        return None;
    }
    let case: Case = serde_json::from_str(json).ok()?;
    let place = one_city(search_offline("南昌").ok()?).ok()?;
    let sample = match case.provider {
        "cma" | "open-meteo" => {
            parse_open_meteo(&case.body, &place, case.fetched_at, case.provider == "cma")
        }
        "seven-timer" => {
            parse_seven_timer(&case.body, case.daily.as_deref(), &place, case.fetched_at)
        }
        _ => return None,
    }
    .ok()?;
    Some(legacy_projection(sample))
}

// Use the fields shared by both parsers for a deterministic Rust Anything recording.
fn legacy_projection(sample: Forecast) -> Value {
    let number = |value: f64| {
        if value.fract() == 0.0 {
            json!(value as i64)
        } else {
            json!(value)
        }
    };
    json!({
        "code": sample.code, "feelsLike": sample.feels_like.map(number), "fetchedAt": sample.fetched_at,
        "high": sample.high.map(number), "isDay": sample.is_day, "issuedAt": sample.issued_at, "location": sample.location,
        "low": sample.low.map(number), "source": sample.source, "sunrise": sample.sunrise.unwrap_or_default(),
        "sunset": sample.sunset.unwrap_or_default(), "temp": number(sample.temp), "timezone": sample.timezone,
        "updatedAt": sample.updated_at, "utcOffsetSeconds": sample.utc_offset_seconds, "validUntil": sample.valid_until
    })
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    if matches!(args.as_slice(), [arg] if arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    run(&args).unwrap_or_else(|error| {
        eprintln!("{error}");
        ExitCode::from(2)
    })
}
