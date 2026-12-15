//! Async YouTube Music InnerTube backend for `pineapplemusic`.

pub mod convert;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

pub use innertube_rs::{DeviceAndUserCode, OAuth2ClientID, OAuth2Tokens};
use innertube_rs::endpoints::music::{
    parse_music_album_response, parse_music_artist_response, parse_music_home_response,
    parse_music_playlist_details_response,
};
use innertube_rs::endpoints::player::{resolve_stream_url_full, select_format};
use innertube_rs::{
    FormatFilter, FormatType, GetVideoInfoOptions, Innertube, MusicSearchFilter, QualityPreference,
    SessionOptions,
};
use pm_core::{
    AlbumSummary, ArtistSummary, AudioQuality, HomeChip, HomeFeed, HomeSection, Lyrics,
    PlaylistSummary, SearchResults, Track,
};
use serde_json::{Value, json};
use thiserror::Error;
use tracing::{debug, info, warn};

use crate::convert::{
    album_from_ytm, artist_from_ytm, home_sections_from_ytm, lyrics_from_ytm,
    parse_format_duration, playlist_from_ytm, search_results_from_ytm, thumbnail_from_url,
    track_from_ytm,
};

/// Errors returned by the YouTube Music InnerTube backend.
#[derive(Debug, Error)]
pub enum YtmError {
    #[error("innertube request failed: {0}")]
    Innertube(#[from] innertube_rs::InnertubeError),
    #[error("resolved stream format did not include a playable URL")]
    MissingStreamUrl,
    #[error("all stream candidates were rejected or empty: {0}")]
    StreamUnreachable(String),
}

/// Resolved direct audio stream URL and format metadata for playback or download.
#[derive(Debug, Clone)]
pub struct ResolvedAudioStream {
    pub video_id: String,
    pub url: String,
    pub user_agent: &'static str,
    pub mime_type: String,
    pub bitrate: u64,
    pub content_length: Option<u64>,
    pub duration: Option<Duration>,
    /// Verified leading bytes fetched during stream reachability probing (`0..N`) so playback
    /// and downloads can start immediately without re-requesting the first chunk.
    pub initial_bytes: Vec<u8>,
}

/// Maps a resolved YouTube CDN URL's `c=<CLIENT>` parameter to the matching `User-Agent`.
pub fn stream_user_agent(url: &str) -> &'static str {
    if let Ok(parsed) = reqwest::Url::parse(url) {
        if let Some((_, client_val)) = parsed.query_pairs().find(|(k, _)| k == "c") {
            match client_val.as_ref() {
                "ANDROID" => return innertube_rs::constants::clients::ANDROID_USER_AGENT,
                "ANDROID_VR" => return innertube_rs::constants::clients::ANDROID_VR_USER_AGENT,
                "IOS" => return innertube_rs::constants::clients::IOS_USER_AGENT,
                "VISIONOS" => return innertube_rs::constants::clients::VISIONOS_USER_AGENT,
                "MWEB" => return innertube_rs::constants::clients::MWEB_USER_AGENT,
                _ => {}
            }
        }
    }
    innertube_rs::constants::DEFAULT_USER_AGENT
}

/// Appends YouTube `videoplayback` query-string range parameters (`&range=start-end&rn=idx`).
pub fn append_youtube_range(url: &str, start: u64, end: u64, rn: u32) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}range={start}-{end}&rn={rn}")
}

/// Applies YouTube CDN client `User-Agent` and browser headers onto a stream HTTP request.
pub fn stream_get_request(
    client: &reqwest::Client,
    url: &str,
    user_agent: &str,
) -> reqwest::RequestBuilder {
    client
        .get(url)
        .header(reqwest::header::USER_AGENT, user_agent)
        .header("Origin", "https://www.youtube.com")
        .header("Referer", "https://www.youtube.com/")
        .header(reqwest::header::ACCEPT, "*/*")
}

/// Explore feed data containing top songs, new releases, and mood/genre tags.
#[derive(Debug, Clone, Default)]
pub struct ExploreData {
    pub top_songs: Vec<Track>,
    pub new_releases: Vec<AlbumSummary>,
    pub moods_and_genres: Vec<String>,
}

/// Full album details and tracklist.
#[derive(Debug, Clone)]
pub struct AlbumDetail {
    pub summary: AlbumSummary,
    pub description: Option<String>,
    pub background_url: Option<String>,
    pub tracks: Vec<Track>,
}

/// Full artist page with top songs, albums, and singles.
#[derive(Debug, Clone)]
pub struct ArtistDetail {
    pub summary: ArtistSummary,
    pub description: Option<String>,
    pub background_url: Option<String>,
    pub top_songs: Vec<Track>,
    pub albums: Vec<AlbumSummary>,
    pub singles: Vec<AlbumSummary>,
}

/// Full playlist details and initial tracks.
#[derive(Debug, Clone)]
pub struct PlaylistDetail {
    pub summary: PlaylistSummary,
    pub description: Option<String>,
    pub background_url: Option<String>,
    pub tracks: Vec<Track>,
}

/// Asynchronous YouTube Music client backed by `innertube-rs`.
#[derive(Clone)]
pub struct YtmClient {
    inner: Arc<Innertube>,
}

impl YtmClient {
    /// Initializes an anonymous or cookie-authenticated YouTube Music client.
    pub async fn connect(cookie: Option<String>) -> Result<Self, YtmError> {
        let mut options = SessionOptions::default();
        options.cookie = cookie;
        let inner = Innertube::with_options(options).await?;
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    /// Exposes the underlying `reqwest::Client` configured for YouTube CDN transfers.
    pub fn http_client(&self) -> &reqwest::Client {
        &self.inner.session.http_client
    }

    pub fn is_authenticated(&self) -> bool {
        self.inner.session.is_authenticated()
    }

    pub async fn request_oauth_code(&self) -> Result<(OAuth2ClientID, DeviceAndUserCode), YtmError> {
        Ok(self.inner.request_oauth_code().await?)
    }

    pub async fn poll_oauth_token(
        &self,
        client: &OAuth2ClientID,
        code: &DeviceAndUserCode,
    ) -> Result<OAuth2Tokens, YtmError> {
        Ok(self.inner.poll_oauth_token(client, code).await?)
    }

    pub async fn sign_in_with_tokens(&self, tokens: OAuth2Tokens) -> Result<(), YtmError> {
        self.inner.session.sign_in_with_tokens(tokens).await?;
        Ok(())
    }

    async fn post_browse(&self, browse_id: &str, params: Option<&str>) -> Result<Value, YtmError> {
        let mut payload = json!({ "browseId": browse_id });
        if let Some(p) = params {
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("params".to_owned(), json!(p));
            }
        }
        let resp = self
            .inner
            .session
            .post_innertube_client("YTMUSIC", "/browse", payload)
            .await?;
        Ok(resp.json::<Value>().await.map_err(innertube_rs::InnertubeError::Network)?)
    }

    /// Fetches personalized or anonymous YouTube Music Home shelves (`FEmusic_home`), mood chips,
    /// and the server-supplied top ambient background URL (`response.background`).
    pub async fn home_feed(&self, params: Option<&str>) -> Result<HomeFeed, YtmError> {
        let raw = self.post_browse("FEmusic_home", params).await?;
        let feed = parse_music_home_response(&raw)?;
        Ok(HomeFeed {
            sections: home_sections_from_ytm(feed),
            chips: extract_home_chips(&raw),
            background_url: extract_background_url(&raw),
        })
    }

    /// Fetches personalized or anonymous YouTube Music Home shelves.
    pub async fn home(&self) -> Result<Vec<HomeSection>, YtmError> {
        Ok(self.home_feed(None).await?.sections)
    }

    /// Fetches YouTube Music Explore charts, new releases, and moods.
    pub async fn explore(&self) -> Result<ExploreData, YtmError> {
        let explore = self.inner.music().get_explore().await?;
        Ok(ExploreData {
            top_songs: explore.top_songs.into_iter().map(track_from_ytm).collect(),
            new_releases: explore
                .new_releases
                .into_iter()
                .map(album_from_ytm)
                .collect(),
            moods_and_genres: explore.moods_and_genres,
        })
    }

    /// Searches YouTube Music across songs, albums, artists, and playlists.
    pub async fn search(&self, query: &str) -> Result<SearchResults, YtmError> {
        let raw = self.inner.music().search(query, None).await?;
        let mut results = search_results_from_ytm(query, raw);

        // Unfiltered YTM search occasionally returns sparse song lists; query Songs directly when empty.
        if results.songs.is_empty() {
            if let Ok(songs_only) = self
                .inner
                .music()
                .search(query, Some(MusicSearchFilter::Songs))
                .await
            {
                results.songs = songs_only.songs.into_iter().map(track_from_ytm).collect();
            }
        }
        Ok(results)
    }

    /// Searches a specific YouTube Music category.
    pub async fn search_filtered(
        &self,
        query: &str,
        filter: MusicSearchFilter,
    ) -> Result<SearchResults, YtmError> {
        let raw = self.inner.music().search(query, Some(filter)).await?;
        Ok(search_results_from_ytm(query, raw))
    }

    /// Fetches full album metadata and tracklist.
    pub async fn album(&self, browse_id: &str) -> Result<AlbumDetail, YtmError> {
        let raw = self.post_browse(browse_id, None).await?;
        let view = parse_music_album_response(browse_id, &raw)?;
        let background_url = extract_background_url(&raw).or_else(|| view.thumbnail.clone());
        let artist = view.artist.or_else(|| {
            view.artists
                .first()
                .map(|a| a.name.clone())
        });
        Ok(AlbumDetail {
            summary: AlbumSummary {
                browse_id: view.browse_id,
                title: view.title,
                artist,
                year: view.year,
                thumbnails: thumbnail_from_url(view.thumbnail),
                is_explicit: view.is_explicit,
            },
            description: view.description,
            background_url,
            tracks: view.tracks.into_iter().map(track_from_ytm).collect(),
        })
    }

    /// Fetches full artist details, top songs, albums, and singles.
    pub async fn artist(&self, browse_id: &str) -> Result<ArtistDetail, YtmError> {
        let clean_id = browse_id.trim_start_matches("ytchannel:").trim();
        let clean_id = clean_id.strip_prefix("MPLA").unwrap_or(clean_id);
        let raw = self.post_browse(clean_id, None).await?;
        let page = parse_music_artist_response(clean_id, &raw)?;
        let background_url = extract_background_url(&raw);
        Ok(ArtistDetail {
            summary: ArtistSummary {
                browse_id: page.id,
                name: page.name,
                subscribers: page.subscribers,
                thumbnails: thumbnail_from_url(page.thumbnail),
            },
            description: page.description,
            background_url,
            top_songs: page.top_songs.into_iter().map(track_from_ytm).collect(),
            albums: page.albums.into_iter().map(album_from_ytm).collect(),
            singles: page.singles.into_iter().map(album_from_ytm).collect(),
        })
    }

    /// Fetches playlist details and tracks.
    pub async fn playlist(&self, playlist_id: &str) -> Result<PlaylistDetail, YtmError> {
        let clean_browse_id = if playlist_id.starts_with("VL") {
            playlist_id.to_owned()
        } else {
            format!("VL{playlist_id}")
        };
        let raw = self.post_browse(&clean_browse_id, None).await?;
        let view = parse_music_playlist_details_response(playlist_id, &raw)?;
        let background_url = extract_background_url(&raw).or_else(|| view.thumbnail.clone());
        Ok(PlaylistDetail {
            summary: PlaylistSummary {
                browse_id: view.id,
                title: view.title,
                author: view.author.map(|a| a.name),
                track_count: view.track_count.map(|c| format!("{c} tracks")),
                thumbnails: thumbnail_from_url(view.thumbnail),
            },
            description: view.description,
            background_url,
            tracks: view.tracks.into_iter().map(track_from_ytm).collect(),
        })
    }

    /// Fetches YouTube Music up-next / radio recommendations for a seed track.
    pub async fn radio_tracks(&self, video_id: &str) -> Result<Vec<Track>, YtmError> {
        let page = self.inner.music().get_radio_page(video_id, None).await?;
        Ok(page.tracks.into_iter().map(track_from_ytm).collect())
    }

    /// Fetches YouTube Music lyrics for a track when available.
    pub async fn lyrics(&self, video_id: &str) -> Result<Option<Lyrics>, YtmError> {
        let raw = self.inner.music().get_lyrics(video_id).await?;
        Ok(lyrics_from_ytm(raw))
    }

    /// Fetches liked playlists when authenticated.
    pub async fn library_playlists(&self) -> Result<Vec<PlaylistSummary>, YtmError> {
        let page = self
            .inner
            .music()
            .get_library_page(innertube_rs::MusicLibraryKind::Playlists, None)
            .await?;
        Ok(page.playlists.into_iter().map(playlist_from_ytm).collect())
    }

    /// Fetches subscribed/library artists when authenticated.
    pub async fn library_artists(&self) -> Result<Vec<ArtistSummary>, YtmError> {
        let page = self
            .inner
            .music()
            .get_library_page(innertube_rs::MusicLibraryKind::Artists, None)
            .await?;
        Ok(page.artists.into_iter().map(artist_from_ytm).collect())
    }

    /// Fetches liked songs when authenticated.
    pub async fn library_songs(&self) -> Result<Vec<Track>, YtmError> {
        let page = self
            .inner
            .music()
            .get_library_page(innertube_rs::MusicLibraryKind::Songs, None)
            .await?;
        Ok(page.songs.into_iter().map(track_from_ytm).collect())
    }

    /// Resolves and verifies a playable MP4/AAC audio stream URL for `video_id`.
    ///
    /// Probes each candidate stream URL across unblocked InnerTube clients (`VISIONOS`, `IOS`,
    /// `AutoFallback`, `ANDROID_VR`, `ANDROID`, `YTMUSIC`) using a matching `User-Agent` and a
    /// 64 KB + 1 KB continuation range check so clients that reject follow-up chunks fail fast
    /// during resolution rather than stalling or dropping playback mid-track.
    pub async fn resolve_audio_stream(
        &self,
        video_id: &str,
        quality: AudioQuality,
    ) -> Result<ResolvedAudioStream, YtmError> {
        let pref = match quality {
            AudioQuality::High | AudioQuality::Medium => QualityPreference::Highest,
            AudioQuality::Low => QualityPreference::Lowest,
        };

        // `rodio`/`symphonia` in `pm-audio` decodes MP4/AAC natively (no WebM/Opus demuxer).
        let filter = FormatFilter {
            format_type: FormatType::AudioOnly,
            quality: pref,
            container: Some("mp4".to_owned()),
        };

        let strategies = stream_client_strategies(self.is_authenticated());
        let mut seen_urls = HashSet::new();
        let mut last_innertube_err: Option<innertube_rs::InnertubeError> = None;
        let mut last_probe_err: Option<String> = None;

        for &strategy in strategies {
            let (source, fmt_res) = match strategy {
                StreamStrategy::AutoFallback => (
                    "fallback",
                    self.inner.get_streaming_data(video_id, &filter).await,
                ),
                StreamStrategy::Explicit(client_name) => (
                    client_name,
                    self.fetch_client_format(client_name, video_id, &filter).await,
                ),
            };

            let fmt = match fmt_res {
                Ok(fmt) => fmt,
                Err(err) => {
                    warn!(video_id, source, %err, "stream lookup failed, trying next client");
                    last_innertube_err = Some(err);
                    continue;
                }
            };

            let Some(mut stream) = Self::stream_from_format(video_id, fmt, source) else {
                continue;
            };
            if !seen_urls.insert(stream.url.clone()) {
                continue;
            }

            match self.probe_stream_readable(&mut stream).await {
                Ok(()) => {
                    info!(
                        video_id,
                        source,
                        prebuffered_bytes = stream.initial_bytes.len(),
                        "selected verified audio stream"
                    );
                    return Ok(stream);
                }
                Err(reason) => {
                    warn!(
                        video_id,
                        source,
                        %reason,
                        "resolved candidate stream unusable, trying next client"
                    );
                    last_probe_err = Some(format!("{source}: {reason}"));
                }
            }
        }

        if let Some(reason) = last_probe_err {
            return Err(YtmError::StreamUnreachable(reason));
        }
        match last_innertube_err {
            Some(err) => Err(YtmError::Innertube(err)),
            None => Err(YtmError::MissingStreamUrl),
        }
    }

    async fn fetch_client_format(
        &self,
        client_name: &str,
        video_id: &str,
        filter: &FormatFilter,
    ) -> innertube_rs::Result<innertube_rs::StreamingFormat> {
        let options = GetVideoInfoOptions {
            client: Some(client_name.to_owned()),
            ..Default::default()
        };
        let info = self.inner.get_basic_info(video_id, Some(&options)).await?;
        let mut fmt = select_format(&info.player_response, filter)?.clone();
        fmt.url = Some(resolve_stream_url_full(
            &fmt,
            &self.inner.player.decipherer,
            self.inner.session.po_token.as_deref(),
            None,
        )?);
        fmt.signature_cipher = None;
        fmt.cipher = None;
        Ok(fmt)
    }

    async fn fetch_probe_range(
        &self,
        stream: &ResolvedAudioStream,
        is_googlevideo: bool,
        start: u64,
        end: u64,
        rn: u32,
    ) -> Result<(Option<u64>, Vec<u8>), String> {
        let probe_url = if is_googlevideo {
            append_youtube_range(&stream.url, start, end, rn)
        } else {
            stream.url.clone()
        };

        let mut req = stream_get_request(self.http_client(), &probe_url, stream.user_agent)
            .timeout(Duration::from_secs(4));
        if !is_googlevideo {
            req = req.header(reqwest::header::RANGE, format!("bytes={start}-{end}"));
        }

        let resp = req
            .send()
            .await
            .map_err(|e| format!("probe request failed (rn={rn}): {e}"))?;
        let status = resp.status();
        if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(format!("HTTP {status} (rn={rn})"));
        }

        let discovered_total = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|h| h.to_str().ok())
            .and_then(|cr| cr.rsplit('/').next())
            .and_then(|s| s.trim().parse::<u64>().ok());

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("probe read failed (rn={rn}): {e}"))?;
        if bytes.is_empty() {
            return Err(format!("empty 0-byte response body (rn={rn})"));
        }

        Ok((discovered_total, bytes.to_vec()))
    }

    async fn probe_stream_readable(&self, stream: &mut ResolvedAudioStream) -> Result<(), String> {
        const PROBE_END_BYTE: u64 = 65_535;
        let is_googlevideo = stream.url.contains("googlevideo.com");
        let (discovered_total, mut prefix) = self
            .fetch_probe_range(stream, is_googlevideo, 0, PROBE_END_BYTE, 0)
            .await?;

        if stream.content_length.is_none() {
            stream.content_length = discovered_total;
        }

        // Verify that follow-up range requests also work before accepting the candidate; clients
        // such as ANDROID_VR often pass byte 0 (`rn=0`) but return 403/EOF on chunk 1 (`rn=1`).
        let first_len = prefix.len() as u64;
        if is_googlevideo
            && first_len == PROBE_END_BYTE + 1
            && stream.content_length.is_none_or(|len| len > first_len)
        {
            let cont_end = stream
                .content_length
                .map_or(first_len + 1023, |len| (first_len + 1023).min(len - 1));
            let (_total2, tail) = self
                .fetch_probe_range(stream, true, first_len, cont_end, 1)
                .await?;
            prefix.extend_from_slice(&tail);
        }

        stream.initial_bytes = prefix;
        Ok(())
    }

    fn stream_from_format(
        video_id: &str,
        fmt: innertube_rs::StreamingFormat,
        source: &str,
    ) -> Option<ResolvedAudioStream> {
        let url = fmt.url.clone()?;
        let user_agent = stream_user_agent(&url);
        debug!(
            video_id,
            source,
            mime = %fmt.mime_type,
            bitrate = fmt.bitrate,
            "resolved audio stream"
        );
        Some(ResolvedAudioStream {
            video_id: video_id.to_owned(),
            url,
            user_agent,
            content_length: fmt
                .content_length
                .as_deref()
                .and_then(|s| s.parse::<u64>().ok()),
            duration: parse_format_duration(&fmt),
            mime_type: fmt.mime_type,
            bitrate: fmt.bitrate,
            initial_bytes: Vec::new(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamStrategy {
    AutoFallback,
    Explicit(&'static str),
}

fn stream_client_strategies(authenticated: bool) -> &'static [StreamStrategy] {
    if authenticated {
        &[
            StreamStrategy::Explicit("YTMUSIC"),
            StreamStrategy::Explicit("VISIONOS"),
            StreamStrategy::Explicit("IOS"),
            StreamStrategy::AutoFallback,
            StreamStrategy::Explicit("ANDROID_VR"),
            StreamStrategy::Explicit("ANDROID"),
        ]
    } else {
        // Prioritize VISIONOS/IOS adaptive formats directly, avoiding PO-token-blocked clients first.
        &[
            StreamStrategy::Explicit("VISIONOS"),
            StreamStrategy::Explicit("IOS"),
            StreamStrategy::AutoFallback,
            StreamStrategy::Explicit("ANDROID_VR"),
            StreamStrategy::Explicit("ANDROID"),
            StreamStrategy::Explicit("YTMUSIC"),
        ]
    }
}

/// Extracts the highest-resolution `background.musicThumbnailRenderer` URL from a `/browse` payload.
pub fn extract_background_url(raw: &Value) -> Option<String> {
    let thumbs = raw
        .pointer("/background/musicThumbnailRenderer/thumbnail/thumbnails")
        .and_then(Value::as_array)?;
    thumbs
        .iter()
        .filter_map(|t| {
            let url = t.get("url").and_then(Value::as_str)?.trim();
            if url.is_empty() {
                return None;
            }
            let w = t.get("width").and_then(Value::as_u64).unwrap_or(1);
            let h = t.get("height").and_then(Value::as_u64).unwrap_or(1);
            Some((w.saturating_mul(h), url.to_owned()))
        })
        .max_by_key(|(area, _)| *area)
        .map(|(_, url)| url)
}

/// Extracts Home filter mood/category chips (`chipCloudRenderer.chips`) from a `/browse` payload.
pub fn extract_home_chips(raw: &Value) -> Vec<HomeChip> {
    let Some(chips) = raw
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/header/chipCloudRenderer/chips")
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    chips
        .iter()
        .filter_map(|entry| {
            let chip = entry.get("chipCloudChipRenderer")?;
            let label = chip
                .pointer("/text/runs")
                .and_then(Value::as_array)
                .map(|runs| {
                    runs.iter()
                        .filter_map(|r| r.get("text").and_then(Value::as_str))
                        .collect::<String>()
                })
                .filter(|s| !s.is_empty())?;
            let is_selected = chip
                .get("isSelected")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let params = if is_selected {
                chip.pointer("/onDeselectedCommand/browseEndpoint/params")
            } else {
                chip.pointer("/navigationEndpoint/browseEndpoint/params")
            }
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
            Some(HomeChip {
                label,
                params,
                is_selected,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_quality_maps_cleanly_in_resolved_stream_struct() {
        let stream = ResolvedAudioStream {
            video_id: "vid".to_owned(),
            url: "https://example.com/audio.m4a".to_owned(),
            user_agent: innertube_rs::constants::DEFAULT_USER_AGENT,
            mime_type: "audio/mp4; codecs=\"mp4a.40.2\"".to_owned(),
            bitrate: 128_000,
            content_length: Some(3_000_000),
            duration: Some(Duration::from_secs(180)),
            initial_bytes: Vec::new(),
        };
        assert_eq!(stream.video_id, "vid");
        assert_eq!(stream.bitrate, 128_000);
    }

    #[test]
    fn stream_helpers_match_client_ua_and_append_range() {
        assert_eq!(
            stream_user_agent("https://rr1.googlevideo.com/videoplayback?c=ANDROID_VR&itag=140"),
            innertube_rs::constants::clients::ANDROID_VR_USER_AGENT
        );
        assert_eq!(
            stream_user_agent("https://rr1.googlevideo.com/videoplayback?c=IOS&itag=140"),
            innertube_rs::constants::clients::IOS_USER_AGENT
        );
        assert_eq!(
            stream_user_agent("https://rr1.googlevideo.com/videoplayback?c=VISIONOS&itag=140"),
            innertube_rs::constants::clients::VISIONOS_USER_AGENT
        );
        assert_eq!(
            append_youtube_range("https://example.com/vp?itag=140", 0, 1023, 0),
            "https://example.com/vp?itag=140&range=0-1023&rn=0"
        );
        assert_eq!(
            append_youtube_range("https://example.com/vp", 512, 1023, 1),
            "https://example.com/vp?range=512-1023&rn=1"
        );
        assert_eq!(
            stream_client_strategies(false)[0],
            StreamStrategy::Explicit("VISIONOS")
        );
        assert_eq!(
            stream_client_strategies(false)[1],
            StreamStrategy::Explicit("IOS")
        );
        assert_eq!(
            stream_client_strategies(true)[0],
            StreamStrategy::Explicit("YTMUSIC")
        );
    }

    #[test]
    fn extracts_largest_background_url_and_mood_chips() {
        let payload = json!({
            "background": {
                "musicThumbnailRenderer": {
                    "thumbnail": {
                        "thumbnails": [
                            { "url": "https://example.com/small.jpg", "width": 60, "height": 60 },
                            { "url": "https://example.com/hero.jpg", "width": 1500, "height": 844 }
                        ]
                    }
                }
            },
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "header": {
                                        "chipCloudRenderer": {
                                            "chips": [
                                                {
                                                    "chipCloudChipRenderer": {
                                                        "text": { "runs": [{ "text": "Workout" }] },
                                                        "isSelected": false,
                                                        "navigationEndpoint": {
                                                            "browseEndpoint": { "browseId": "FEmusic_home", "params": "workout_p" }
                                                        }
                                                    }
                                                },
                                                {
                                                    "chipCloudChipRenderer": {
                                                        "text": { "runs": [{ "text": "Relax" }] },
                                                        "isSelected": true,
                                                        "onDeselectedCommand": {
                                                            "browseEndpoint": { "browseId": "FEmusic_home" }
                                                        }
                                                    }
                                                }
                                            ]
                                        }
                                    }
                                }
                            }
                        }
                    }]
                }
            }
        });

        assert_eq!(
            extract_background_url(&payload).as_deref(),
            Some("https://example.com/hero.jpg")
        );
        let chips = extract_home_chips(&payload);
        assert_eq!(chips.len(), 2);
        assert_eq!(chips[0].label, "Workout");
        assert!(!chips[0].is_selected);
        assert_eq!(chips[0].params.as_deref(), Some("workout_p"));
        assert_eq!(chips[1].label, "Relax");
        assert!(chips[1].is_selected);
        assert_eq!(chips[1].params, None);
    }
}
