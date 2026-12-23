//! Async YouTube Music InnerTube backend for `pineapplemusic`.

pub mod browse;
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
    AlbumSummary, ArtistSummary, AudioQuality, BrowsePage, HomeChip, HomeFeed, HomeSection, Lyrics,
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

/// Shared single-use holder for an already-open streaming HTTP response handed off
/// from `probe_stream_readable` into `pm-audio` or offline downloaders.
#[derive(Clone, Default)]
pub struct PendingStreamBody(Arc<std::sync::Mutex<Option<reqwest::Response>>>);

impl std::fmt::Debug for PendingStreamBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PendingStreamBody(..)")
    }
}

impl PendingStreamBody {
    pub fn new(response: reqwest::Response) -> Self {
        Self(Arc::new(std::sync::Mutex::new(Some(response))))
    }

    pub fn take(&self) -> Option<reqwest::Response> {
        self.0.lock().unwrap().take()
    }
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
    /// Remaining open HTTP response for Chunk 0 when using single-request live handoff.
    pub live_response: Option<PendingStreamBody>,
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

    /// Fetches any YouTube Music `WEB_REMIX` browse page (`FEmusic_home`, `FEmusic_explore`,
    /// `FEmusic_new_releases`, `FEmusic_charts`, `FEmusic_moods_and_genres`, category/mood pages,
    /// and shelf `"More"` destinations) preserving exact server shelves, order, and verbatim text.
    pub async fn browse_page(
        &self,
        browse_id: &str,
        params: Option<&str>,
    ) -> Result<BrowsePage, YtmError> {
        let raw = self.post_browse(browse_id, params).await?;
        Ok(browse::parse_browse_page(browse_id, &raw))
    }

    /// Fetches the next continuation page for a YouTube Music `WEB_REMIX` browse feed.
    pub async fn browse_continuation(
        &self,
        browse_id: &str,
        continuation: &str,
    ) -> Result<BrowsePage, YtmError> {
        let resp = self
            .inner
            .session
            .post_innertube_client_continuation("YTMUSIC", "/browse", json!({}), Some(continuation))
            .await?;
        let raw = resp
            .json::<Value>()
            .await
            .map_err(innertube_rs::InnertubeError::Network)?;
        Ok(browse::parse_browse_page(browse_id, &raw))
    }

    /// Fetches tracks for a `watchPlaylistEndpoint` (Quick Mixes, auto-radios, and `"Play all"` buttons).
    pub async fn watch_playlist_tracks(
        &self,
        playlist_id: &str,
        params: Option<&str>,
    ) -> Result<Vec<Track>, YtmError> {
        let mut payload = json!({
            "playlistId": playlist_id,
            "isAudioOnly": true,
        });
        if let Some(p) = params
            && let Some(obj) = payload.as_object_mut()
        {
            obj.insert("params".to_owned(), json!(p));
        }
        let resp = self
            .inner
            .session
            .post_innertube_client("YTMUSIC", "/next", payload)
            .await?;
        let raw = resp
            .json::<Value>()
            .await
            .map_err(innertube_rs::InnertubeError::Network)?;
        Ok(browse::parse_watch_playlist_tracks(&raw))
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

    /// Searches YouTube Music across songs, videos, albums, artists, and playlists concurrently.
    pub async fn search(&self, query: &str) -> Result<SearchResults, YtmError> {
        let music = self.inner.music();
        let (songs_res, videos_res, albums_res, artists_res, playlists_res) = tokio::join!(
            music.search(query, Some(MusicSearchFilter::Songs)),
            music.search(query, Some(MusicSearchFilter::Videos)),
            music.search(query, Some(MusicSearchFilter::Albums)),
            music.search(query, Some(MusicSearchFilter::Artists)),
            music.search(query, Some(MusicSearchFilter::Playlists)),
        );

        if songs_res.is_err()
            && videos_res.is_err()
            && albums_res.is_err()
            && artists_res.is_err()
            && playlists_res.is_err()
        {
            if let Err(err) = songs_res {
                return Err(YtmError::Innertube(err));
            }
        }

        let songs: Vec<Track> = songs_res
            .ok()
            .into_iter()
            .flat_map(|r| r.songs)
            .map(track_from_ytm)
            .filter(|t| convert::is_playable_video_id(&t.video_id))
            .collect();
        let song_ids: HashSet<&str> = songs.iter().map(|s| s.video_id.as_str()).collect();
        let videos: Vec<Track> = videos_res
            .ok()
            .into_iter()
            .flat_map(|r| r.videos)
            .map(track_from_ytm)
            .filter(|t| convert::is_playable_video_id(&t.video_id))
            .filter(|t| !song_ids.contains(t.video_id.as_str()))
            .collect();
        let albums = albums_res
            .ok()
            .into_iter()
            .flat_map(|r| r.albums)
            .map(album_from_ytm)
            .collect();
        let artists = artists_res
            .ok()
            .into_iter()
            .flat_map(|r| r.artists)
            .map(artist_from_ytm)
            .collect();
        let playlists = playlists_res
            .ok()
            .into_iter()
            .flat_map(|r| r.playlists)
            .map(playlist_from_ytm)
            .collect();

        Ok(SearchResults {
            query: query.to_owned(),
            songs,
            videos,
            albums,
            artists,
            playlists,
        })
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
    /// Opens the leading Chunk 0 (`0..1 MB`) directly on unblocked clients (`VISIONOS`, `IOS`) and
    /// hands off the live HTTP response after reading the first `16 KB` so audio playback begins
    /// in a single CDN round-trip without re-requesting bytes.
    pub async fn resolve_audio_stream(
        &self,
        video_id: &str,
        quality: AudioQuality,
    ) -> Result<ResolvedAudioStream, YtmError> {
        if !convert::is_playable_video_id(video_id) {
            return Err(YtmError::StreamUnreachable(format!(
                "\"{video_id}\" is not a playable video ID"
            )));
        }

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
        let mut unavailable_count: u8 = 0;

        for &strategy in strategies {
            let (source, fmt_res) = match strategy {
                StreamStrategy::Explicit(client_name) => (
                    client_name,
                    self.fetch_client_format(client_name, video_id, &filter).await,
                ),
            };

            let fmt = match fmt_res {
                Ok(fmt) => fmt,
                Err(err) => {
                    warn!(video_id, source, %err, "stream lookup failed, trying next client");
                    let is_unavailable = matches!(
                        &err,
                        innertube_rs::InnertubeError::Restricted(msg)
                            if msg.contains("This video is unavailable")
                    );
                    last_innertube_err = Some(err);
                    if is_unavailable {
                        unavailable_count = unavailable_count.saturating_add(1);
                        if unavailable_count >= 2 {
                            break;
                        }
                    }
                    continue;
                }
            };

            let Some(mut stream) = Self::stream_from_format(video_id, fmt, source) else {
                continue;
            };
            if !seen_urls.insert(stream.url.clone()) {
                continue;
            }

            match self.probe_stream_readable(source, &mut stream).await {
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

        let mut req = stream_get_request(self.http_client(), &probe_url, stream.user_agent);
        if !is_googlevideo {
            req = req.header(reqwest::header::RANGE, format!("bytes={start}-{end}"));
        }

        let resp = tokio::time::timeout(Duration::from_secs(4), req.send())
            .await
            .map_err(|_| format!("probe request timed out (rn={rn})"))?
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

        let bytes = tokio::time::timeout(Duration::from_secs(4), resp.bytes())
            .await
            .map_err(|_| format!("probe read timed out (rn={rn})"))?
            .map_err(|e| format!("probe read failed (rn={rn}): {e}"))?;
        if bytes.is_empty() {
            return Err(format!("empty 0-byte response body (rn={rn})"));
        }

        Ok((discovered_total, bytes.to_vec()))
    }

    async fn probe_stream_readable(
        &self,
        source: &str,
        stream: &mut ResolvedAudioStream,
    ) -> Result<(), String> {
        const PROBE_PREFIX_BYTES: usize = 16 * 1024;
        const CHUNK0_SIZE: u64 = 1024 * 1024;
        let is_googlevideo = stream.url.contains("googlevideo.com");

        // Clients such as ANDROID_VR often allow rn=0 and 403 on rn=1; check both in 1 parallel RTT.
        if is_googlevideo && matches!(source, "ANDROID_VR" | "ANDROID") {
            let cont_end = stream
                .content_length
                .map_or(17_407, |len| 17_407.min(len.saturating_sub(1)));
            if cont_end > 16_383 {
                let (r0, r1) = tokio::join!(
                    self.fetch_probe_range(stream, true, 0, 16_383, 0),
                    self.fetch_probe_range(stream, true, 16_384, cont_end, 1),
                );
                let (total0, mut prefix) = r0?;
                let (_total1, tail) = r1?;
                if stream.content_length.is_none() {
                    stream.content_length = total0;
                }
                prefix.extend_from_slice(&tail);
                stream.initial_bytes = prefix;
                stream.live_response = None;
                return Ok(());
            }
        }

        let target_url = if is_googlevideo {
            let end = stream
                .content_length
                .map_or(CHUNK0_SIZE - 1, |len| (CHUNK0_SIZE - 1).min(len.saturating_sub(1)));
            append_youtube_range(&stream.url, 0, end, 0)
        } else {
            stream.url.clone()
        };

        // Timeout applies only to connecting and pulling the 16 KB prefix, keeping `resp` unbounded.
        let mut resp = tokio::time::timeout(
            Duration::from_secs(4),
            stream_get_request(self.http_client(), &target_url, stream.user_agent).send(),
        )
        .await
        .map_err(|_| "probe request timed out".to_owned())?
        .map_err(|e| format!("probe request failed: {e}"))?;

        let status = resp.status();
        if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(format!("HTTP {status}"));
        }

        if stream.content_length.is_none() {
            stream.content_length = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|h| h.to_str().ok())
                .and_then(|cr| cr.rsplit('/').next())
                .and_then(|s| s.trim().parse::<u64>().ok())
                .or_else(|| (!is_googlevideo).then(|| resp.content_length()).flatten());
        }

        let mut prefix = Vec::with_capacity(PROBE_PREFIX_BYTES);
        let mut eof = false;
        while prefix.len() < PROBE_PREFIX_BYTES {
            match tokio::time::timeout(Duration::from_secs(4), resp.chunk()).await {
                Ok(Ok(Some(chunk))) => prefix.extend_from_slice(&chunk),
                Ok(Ok(None)) => {
                    eof = true;
                    break;
                }
                Ok(Err(e)) => return Err(format!("probe read failed: {e}")),
                Err(_) => return Err("probe read timed out".to_owned()),
            }
        }
        if prefix.is_empty() {
            return Err("empty 0-byte response body".to_owned());
        }

        stream.initial_bytes = prefix;
        stream.live_response = (!eof).then(|| PendingStreamBody::new(resp));
        Ok(())
    }

    /// Verifies an externally resolved direct audio URL (e.g. from the WebView2 worker) and
    /// hands off the live Chunk-0 HTTP response using the same single-request path as InnerTube.
    pub async fn probe_direct_audio_url(
        &self,
        video_id: &str,
        url: String,
        user_agent: &str,
        mime_type: String,
    ) -> Result<(Option<u64>, Vec<u8>, Option<PendingStreamBody>), YtmError> {
        const PROBE_PREFIX_BYTES: usize = 16 * 1024;
        const CHUNK0_SIZE: u64 = 1024 * 1024;
        let is_googlevideo = url.contains("googlevideo.com");
        let target_url = if is_googlevideo {
            append_youtube_range(&url, 0, CHUNK0_SIZE - 1, 0)
        } else {
            url.clone()
        };

        let mut resp = tokio::time::timeout(
            Duration::from_secs(4),
            stream_get_request(self.http_client(), &target_url, user_agent).send(),
        )
        .await
        .map_err(|_| YtmError::StreamUnreachable("web stream probe timed out".to_owned()))?
        .map_err(|e| YtmError::StreamUnreachable(format!("web stream probe failed: {e}")))?;

        let status = resp.status();
        if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(YtmError::StreamUnreachable(format!(
                "web stream returned HTTP {status} ({mime_type})"
            )));
        }

        let content_length = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|h| h.to_str().ok())
            .and_then(|cr| cr.rsplit('/').next())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .or_else(|| (!is_googlevideo).then(|| resp.content_length()).flatten());

        let mut prefix = Vec::with_capacity(PROBE_PREFIX_BYTES);
        let mut eof = false;
        while prefix.len() < PROBE_PREFIX_BYTES {
            match tokio::time::timeout(Duration::from_secs(4), resp.chunk()).await {
                Ok(Ok(Some(chunk))) => prefix.extend_from_slice(&chunk),
                Ok(Ok(None)) => {
                    eof = true;
                    break;
                }
                Ok(Err(e)) => {
                    return Err(YtmError::StreamUnreachable(format!(
                        "web stream read failed: {e}"
                    )));
                }
                Err(_) => {
                    return Err(YtmError::StreamUnreachable(
                        "web stream read timed out".to_owned(),
                    ));
                }
            }
        }
        if prefix.is_empty() {
            return Err(YtmError::StreamUnreachable(
                "web stream returned empty 0-byte body".to_owned(),
            ));
        }

        info!(
            video_id,
            source = "WEBVIEW2",
            prebuffered_bytes = prefix.len(),
            "selected verified web-resolved audio stream"
        );
        Ok((
            content_length,
            prefix,
            (!eof).then(|| PendingStreamBody::new(resp)),
        ))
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
            live_response: None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamStrategy {
    Explicit(&'static str),
}

fn stream_client_strategies(authenticated: bool) -> &'static [StreamStrategy] {
    if authenticated {
        &[
            StreamStrategy::Explicit("YTMUSIC"),
            StreamStrategy::Explicit("VISIONOS"),
            StreamStrategy::Explicit("IOS"),
            StreamStrategy::Explicit("ANDROID_VR"),
            StreamStrategy::Explicit("ANDROID"),
        ]
    } else {
        // Go straight to VISIONOS/IOS adaptive formats without burning RTTs on redundant AutoFallback loops.
        &[
            StreamStrategy::Explicit("VISIONOS"),
            StreamStrategy::Explicit("IOS"),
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
            live_response: None,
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
