use std::{
    collections::HashSet,
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::Value;
use url::Url;

use crate::{Error, forecast::FORECAST_LIMIT};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);
const DNS_LIMIT: usize = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Endpoint {
    MsnWeather,
    CmaGrapes,
    OpenMeteo,
    Civil,
    CivilLight,
    Geocoding,
}

impl Endpoint {
    pub(crate) fn base(self) -> &'static str {
        match self {
            Self::MsnWeather => "https://www.msn.cn/zh-cn/weather/forecast",
            Self::CmaGrapes | Self::OpenMeteo => "https://api.open-meteo.com/v1/forecast",
            Self::Civil => "https://www.7timer.info/bin/civil.php",
            Self::CivilLight => "https://www.7timer.info/bin/civillight.php",
            Self::Geocoding => "https://geocoding-api.open-meteo.com/v1/search",
        }
    }

    fn limit(self) -> usize {
        match self {
            Self::MsnWeather => crate::forecast::msn::PAGE_LIMIT,
            Self::Geocoding => 262_144,
            _ => FORECAST_LIMIT,
        }
    }
}

pub(crate) trait Transport {
    fn direct(&self, endpoint: Endpoint, url: &Url) -> Result<String, Error>;
    fn recover(&self, endpoint: Endpoint, url: &Url) -> Result<String, Error>;
}

pub(crate) struct DirectHttps;

#[cfg(windows)]
mod winhttp;
#[cfg(windows)]
use winhttp::download;

#[cfg(not(windows))]
fn download(_: &Url, _: Option<Ipv4Addr>, _: Instant, _: usize) -> Result<String, Error> {
    Err(Error::UnsupportedPlatform)
}

fn public_ipv4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !matches!(
        (a, b, c),
        (0 | 10 | 127 | 224..=255, _, _)
            | (100, 64..=127, _)
            | (169, 254, _)
            | (172, 16..=31, _)
            | (192, 0 | 168, _)
            | (198, 18 | 19, _)
            | (198, 51, 100)
            | (203, 0, 113)
    )
}

fn dns_addresses(body: &str, host: &str) -> Result<Vec<Ipv4Addr>, Error> {
    let response: Value = serde_json::from_str(body).map_err(|_| Error::DnsRecovery)?;
    let question = match response["Question"].as_array().map(Vec::as_slice) {
        Some([one]) => one,
        _ => &response["Question"],
    };
    if response["Status"].as_u64() != Some(0)
        || question["type"].as_u64() != Some(1)
        || !question["name"]
            .as_str()
            .is_some_and(|name| name.trim_end_matches('.').eq_ignore_ascii_case(host))
    {
        return Err(Error::DnsRecovery);
    }
    let mut addresses = Vec::new();
    for row in response["Answer"].as_array().ok_or(Error::DnsRecovery)? {
        if row["type"].as_u64() != Some(1) || row["TTL"].as_u64().is_none() {
            continue;
        }
        if let Some(ip) = row["data"].as_str().and_then(|value| value.parse().ok()) {
            if public_ipv4(ip) && !addresses.contains(&ip) {
                addresses.push(ip);
            }
            if addresses.len() == 2 {
                break;
            }
        }
    }
    if addresses.is_empty() {
        Err(Error::DnsRecovery)
    } else {
        Ok(addresses)
    }
}

impl Transport for DirectHttps {
    fn direct(&self, endpoint: Endpoint, url: &Url) -> Result<String, Error> {
        download(
            url,
            None,
            Instant::now() + REQUEST_TIMEOUT,
            endpoint.limit(),
        )
    }

    fn recover(&self, endpoint: Endpoint, url: &Url) -> Result<String, Error> {
        let exact_base = url.origin().ascii_serialization() + url.path();
        if exact_base != endpoint.base()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::BadResponse);
        }
        let host = url.host_str().expect("validated HTTPS hostname");
        let started = Instant::now();
        let mut attempted = HashSet::new();
        let mut last = Error::DnsRecovery;
        for (server, address, budget) in [
            (
                "https://dns.alidns.com/resolve",
                Ipv4Addr::new(223, 5, 5, 5),
                6,
            ),
            (
                "https://cloudflare-dns.com/dns-query",
                Ipv4Addr::new(1, 1, 1, 1),
                10,
            ),
        ] {
            let deadline = started + Duration::from_secs(budget);
            let dns_deadline = deadline.min(Instant::now() + Duration::from_secs(2));
            let mut resolver = Url::parse(server).expect("fixed public DNS URL");
            resolver
                .query_pairs_mut()
                .extend_pairs([("name", host), ("type", "A")]);
            let Ok(addresses) = download(&resolver, Some(address), dns_deadline, DNS_LIMIT)
                .and_then(|text| dns_addresses(&text, host))
            else {
                continue;
            };
            for address in addresses {
                if Instant::now() >= deadline {
                    break;
                }
                if !attempted.insert(address) {
                    continue;
                }
                match download(url, Some(address), deadline, endpoint.limit()) {
                    Err(error) if error.is_transport() => last = error,
                    result => return result,
                }
            }
        }
        Err(last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dns_keeps_only_public_addresses_for_the_queried_host() {
        let host = "api.open-meteo.com";
        let body = r#"{"Status":0,"Question":[{"name":"api.open-meteo.com.","type":1}],"Answer":[
            {"type":1,"TTL":1,"data":"198.18.0.121"},{"type":1,"TTL":1,"data":"127.0.0.1"},
            {"type":1,"TTL":1,"data":"188.40.99.226"},{"type":1,"TTL":1,"data":"188.40.99.226"},
            {"type":1,"TTL":5,"data":"167.114.211.86"},{"type":1,"TTL":5,"data":"157.90.83.168"}] }"#;
        assert_eq!(
            dns_addresses(body, host).unwrap(),
            [
                Ipv4Addr::new(188, 40, 99, 226),
                Ipv4Addr::new(167, 114, 211, 86)
            ]
        );
        assert_eq!(
            dns_addresses(body, "www.7timer.info"),
            Err(Error::DnsRecovery)
        );
    }
}
