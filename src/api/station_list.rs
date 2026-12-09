// Shortwave - station_list.rs
// Copyright (C) 2026  Bradley Thornton
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

use std::sync::Arc;

use serde::Deserialize;
use url::Url;
use uuid::Uuid;

use crate::api::{Error, StationMetadata, SwStation, http};

/// A JSON station list, as described in the README:
///
/// ```json
/// {
///   "streams": [{"name": "…", "url": "…", "logo": "peak.jpg"}],
///   "images": ["./images/1.jpg"]
/// }
/// ```
///
/// `images` is used as now-playing artwork by applications which serve such
/// lists and has no equivalent in Shortwave, so it is not read at all.
#[derive(Debug, Deserialize)]
struct StationList {
    streams: Vec<StationListEntry>,
}

/// A single entry of a station list. Fields Shortwave does not support
/// (`ducking`, `metadataPattern`, `playCount`, …) are unknown to serde and
/// therefore ignored, so a list may freely grow extra per-station keys.
#[derive(Debug, Deserialize)]
struct StationListEntry {
    name: String,
    url: String,
    #[serde(default)]
    logo: String,
}

impl StationList {
    fn stations(&self, source: &Url) -> Vec<SwStation> {
        self.streams
            .iter()
            .filter_map(|entry| entry.station(source))
            .collect()
    }
}

impl StationListEntry {
    fn station(&self, source: &Url) -> Option<SwStation> {
        let name = self.name.trim();
        let url = Url::parse(self.url.trim()).ok()?;

        // Entries without a name or without a valid stream url can not be played
        if name.is_empty() {
            warn!("Skipping station without a name in station list {source}");
            return None;
        }

        let uuid = station_uuid(source, name, url.as_str());
        let metadata = StationMetadata {
            stationuuid: uuid.clone(),
            name: name.to_string(),
            url: Some(url),
            favicon: resolve_logo(source, &self.logo),
            ..Default::default()
        };

        Some(SwStation::new(&uuid, true, metadata, None))
    }
}

/// Fetch and parse a station list.
///
/// The stations are returned as local stations, so they are never looked up at
/// radio-browser.info. Their `favicon` is an absolute URL, which allows the
/// cover loader to download and cache the logo of the list.
pub async fn fetch_station_list(url: &Url) -> Result<Vec<SwStation>, Error> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Error::UnsupportedUrlScheme);
    }

    debug!("Retrieve station list: {url}");

    let response = http::get(url.clone()).await.map_err(Arc::new)?;

    if !response.status().is_success() {
        return Err(Error::InvalidHttpStatus(response.status().to_string()));
    }

    let text = response.text().await.map_err(Arc::new)?;

    let station_list: StationList = serde_json::from_str(&text).map_err(|err| {
        error!("Unable to deserialize station list: {err}");
        Error::Deserializer(Arc::new(err))
    })?;

    Ok(station_list.stations(url))
}

/// Stable station id for a given list, so that refreshing the list updates the
/// existing library entry instead of adding a duplicate one.
fn station_uuid(source: &Url, name: &str, stream_url: &str) -> String {
    // The unit separator keeps the parts unambiguous, so that two different
    // stations can not end up with the same key.
    let key = format!("{source}\u{1f}{name}\u{1f}{stream_url}");
    Uuid::new_v5(&Uuid::NAMESPACE_URL, key.as_bytes()).to_string()
}

/// `logo` is relative to the directory of the station list (`peak.jpg`,
/// `./images/1.jpg`), unless it already is an absolute URL.
fn resolve_logo(source: &Url, logo: &str) -> Option<Url> {
    let logo = logo.trim().trim_start_matches("./");
    if logo.is_empty() {
        return None;
    }

    let url = Url::parse(logo)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .or_else(|| source.join(logo).ok())?;

    matches!(url.scheme(), "http" | "https").then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> Url {
        Url::parse("https://example.org/streams/main/stations.json").unwrap()
    }

    #[test]
    fn resolve_relative_logo() {
        assert_eq!(
            resolve_logo(&source(), "peak.jpg").unwrap().as_str(),
            "https://example.org/streams/main/peak.jpg"
        );
        assert_eq!(
            resolve_logo(&source(), "./images/1.jpg").unwrap().as_str(),
            "https://example.org/streams/main/images/1.jpg"
        );
    }

    #[test]
    fn resolve_absolute_logo() {
        assert_eq!(
            resolve_logo(&source(), "https://cdn.example.org/logo.png")
                .unwrap()
                .as_str(),
            "https://cdn.example.org/logo.png"
        );
    }

    #[test]
    fn ignore_missing_logo() {
        assert!(resolve_logo(&source(), "").is_none());
        assert!(resolve_logo(&source(), " ").is_none());
    }

    #[test]
    fn station_uuid_is_stable() {
        let url = Url::parse("https://example.org/stream.mp3").unwrap();
        assert_eq!(
            station_uuid(&source(), "Radio", url.as_str()),
            station_uuid(&source(), "Radio", url.as_str())
        );

        // The same station of a different list is a different station
        let other = Url::parse("https://example.org/other/list.json").unwrap();
        assert_ne!(
            station_uuid(&source(), "Radio", url.as_str()),
            station_uuid(&other, "Radio", url.as_str())
        );
    }

    #[test]
    fn parse_station_list() {
        let json = r#"{
            "streams": [
                {"name": " 102.7 The Peak ", "url": "https://example.org/peak.m3u8",
                 "logo": "peak.jpg", "ducking": [{"start": "Ads", "stop": ""}]},
                {"name": "", "url": "https://example.org/invalid.mp3", "logo": ""},
                {"name": "No Logo", "url": "https://example.org/nologo.mp3"}
            ],
            "images": ["./images/1.jpg"]
        }"#;

        let station_list: StationList = serde_json::from_str(json).unwrap();
        let stations = station_list.stations(&source());

        assert_eq!(stations.len(), 2);
        assert_eq!(stations[0].title(), "102.7 The Peak");
        assert_eq!(
            stations[0].metadata().favicon.unwrap().as_str(),
            "https://example.org/streams/main/peak.jpg"
        );
        assert!(stations[0].is_local());
        assert!(stations[1].metadata().favicon.is_none());
    }
}
