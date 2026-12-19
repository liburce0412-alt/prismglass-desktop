use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    Error, Forecast, Place, Source, forecast::FORECAST_LIMIT, parse_open_meteo, parse_seven_timer,
};

const CACHE_LIMIT: u64 = 4 * FORECAST_LIMIT as u64 + 4096;

#[derive(Serialize, Deserialize)]
pub(crate) struct Record {
    pub(crate) location: String,
    pub(crate) fetched_at: i64,
    pub(crate) source: Source,
    pub(crate) body: String,
    pub(crate) daily: Option<String>,
}

impl Record {
    pub(crate) fn new(forecast: &Forecast, body: String, daily: Option<String>) -> Self {
        Self {
            location: forecast.location.clone(),
            fetched_at: forecast.fetched_at,
            source: forecast.source,
            body,
            daily,
        }
    }

    fn forecast(&self, place: &Place) -> Result<Forecast, Error> {
        match self.source {
            Source::MsnWeather => {
                crate::forecast::msn::from_cache(&self.body, place, self.fetched_at)
            }
            Source::SevenTimer => {
                parse_seven_timer(&self.body, self.daily.as_deref(), place, self.fetched_at)
            }
            source => parse_open_meteo(
                &self.body,
                place,
                self.fetched_at,
                source == Source::CmaGrapes,
            ),
        }
    }
}

fn path(root: &Path, place: &Place) -> PathBuf {
    let (lat, lon) = place.coordinates();
    root.join(format!("forecast-{lat}-{lon}.json"))
}

pub(crate) fn load(root: &Path, place: &Place) -> Result<Option<Forecast>, Error> {
    let file = match File::open(path(root, place)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Error::CacheRead),
    };
    let mut bytes = Vec::new();
    file.take(CACHE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::CacheRead)?;
    if bytes.len() as u64 > CACHE_LIMIT {
        return Err(Error::InvalidCache);
    }
    let record: Record = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidCache)?;
    if record.location != place.name {
        return Ok(None);
    }
    record
        .forecast(place)
        .map(Some)
        .map_err(|_| Error::InvalidCache)
}

pub(crate) fn store(root: &Path, place: &Place, record: &Record) -> Result<(), Error> {
    fs::create_dir_all(root).map_err(|_| Error::CacheWrite)?;
    let destination = path(root, place);
    let gate = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(destination.with_extension("lock"))
        .map_err(|_| Error::CacheWrite)?;
    gate.lock().map_err(|_| Error::CacheWrite)?;
    // An overlapping refresh may have finished while this request was in flight.
    if load(root, place)
        .ok()
        .flatten()
        .is_some_and(|sample| sample.fetched_at > record.fetched_at)
    {
        return Ok(());
    }
    let mut file = tempfile::NamedTempFile::new_in(root).map_err(|_| Error::CacheWrite)?;
    serde_json::to_writer(&mut file, record).map_err(|_| Error::CacheWrite)?;
    file.as_file().sync_all().map_err(|_| Error::CacheWrite)?;
    file.persist(destination).map_err(|_| Error::CacheWrite)?;
    Ok(())
}
