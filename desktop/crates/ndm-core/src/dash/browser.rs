//! Explicit resource selections. Nothing is inferred from the page URL and
//! no missing URL is constructed from a neighbouring segment.
use std::collections::HashSet;

use reqwest::Url;
use serde::{Deserialize, Serialize};

use super::parser::{Resource, Track};
use crate::{Error, Result};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserTracks {
    pub video: Vec<String>,
    pub audio: Vec<String>,
    #[serde(default)]
    pub transport_stream: bool,
}

impl std::fmt::Debug for BrowserTracks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserTracks")
            .field("video_count", &self.video.len())
            .field("audio_count", &self.audio.len())
            .field("transport_stream", &self.transport_stream)
            .finish()
    }
}

impl BrowserTracks {
    pub fn validate(&self, source: &Url) -> Result<()> {
        self.tracks(source).map(|_| ())
    }

    pub(super) fn tracks(&self, source: &Url) -> Result<Vec<Track>> {
        let count = self.video.len().saturating_add(self.audio.len());
        if !(2..=512).contains(&count)
            || self.video.is_empty()
            || (self.transport_stream && !self.audio.is_empty())
        {
            return Err(Error::DashUnsupported);
        }
        let mut seen = HashSet::new();
        let mut budget = 512 * 1024usize;
        let mut tracks = Vec::new();
        for (kind, urls) in [("video", &self.video), ("audio", &self.audio)] {
            if urls.is_empty() {
                continue;
            }
            let mut resources = Vec::with_capacity(urls.len());
            let mut previous = None;
            for (index, raw) in urls.iter().enumerate() {
                budget = budget
                    .checked_sub(raw.len())
                    .ok_or(Error::DashUnsupported)?;
                let url = Url::parse(raw).map_err(|_| Error::InvalidDownloadAddress)?;
                if raw.len() > 65_536
                    || !matches!(url.scheme(), "http" | "https")
                    || url.host_str().is_none()
                    || !url.username().is_empty()
                    || url.password().is_some()
                    || url.fragment().is_some()
                    || !seen.insert(url.clone())
                    || (kind == "video" && index == 0 && &url != source)
                    || crate::media_probe::addresses_byte_range(&url)
                {
                    return Err(Error::InvalidDownloadAddress);
                }
                let initialization = !self.transport_stream && urls.len() > 1 && index == 0;
                if urls.len() > 1 && !initialization {
                    if let Some(Resource { url: first, .. }) = resources.first()
                        && (url.origin() != first.origin()
                            || url.path().rsplit_once('/').map(|(dir, _)| dir)
                                != first.path().rsplit_once('/').map(|(dir, _)| dir))
                    {
                        return Err(Error::DashUnsupported);
                    }
                    let (stem, extension) =
                        url.path().rsplit_once('.').ok_or(Error::DashUnsupported)?;
                    let extension = extension.to_ascii_lowercase();
                    let prefix = stem.trim_end_matches(|ch: char| ch.is_ascii_digit());
                    let number = stem[prefix.len()..]
                        .parse::<u64>()
                        .map_err(|_| Error::DashUnsupported)?;
                    let supported = if self.transport_stream {
                        extension == "ts"
                    } else {
                        matches!(extension.as_str(), "m4s" | "cmfv" | "cmfa" | "mp4")
                    };
                    if !supported {
                        return Err(Error::DashUnsupported);
                    }
                    let key = (url.origin(), prefix.to_owned(), extension);
                    if let Some((last_key, last_number)) = previous
                        && (key != last_key || number.checked_sub(1) != Some(last_number))
                    {
                        return Err(Error::DashUnsupported);
                    }
                    previous = Some((key, number));
                }
                resources.push(Resource {
                    url,
                    range: None,
                    initialization,
                });
            }
            tracks.push(Track {
                resources,
                kind,
                group: tracks.len(),
                language: None,
                label: None,
                default: true,
            });
        }
        Ok(tracks)
    }
}

pub(super) fn validate_ts(data: &[u8]) -> Result<()> {
    let (packets, remainder) = data.as_chunks::<188>();
    if packets.is_empty() || !remainder.is_empty() {
        return Err(Error::Dash);
    }
    for packet in packets {
        if packet[0] != 0x47 || packet[1] & 0x80 != 0 || packet[3] & 0x30 == 0 {
            return Err(Error::Dash);
        }
        if packet[3] & 0xc0 != 0 {
            return Err(Error::DashDrmUnsupported);
        }
    }
    Ok(())
}
