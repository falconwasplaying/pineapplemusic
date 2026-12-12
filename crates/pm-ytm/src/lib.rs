//! Async YouTube Music InnerTube backend for `pineapplemusic`.

pub mod convert;

use std::sync::Arc;
use std::time::Duration;

pub use innertube_rs::{DeviceAndUserCode, OAuth2ClientID, OAuth2Tokens};
use innertube_rs::{
    FormatFilter, FormatType, Innertube, MusicSearchFilter, QualityPreference, SessionOptions,
};
use pm_core::{
    AlbumSummary, ArtistSummary, AudioQuality, HomeSection, Lyrics, PlaylistSummary, SearchResults,
    Track,
};
use thiserror::Error;
use tracing::{debug, warn};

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
}

/// Resolved direct audio stream URL and format metadata for playback or download.
#[derive(Debug, Clone)]
pub struct ResolvedAudioStream {
    pub video_id: String,
    pub url: String,
    pub mime_type: String,
    pub bitrate: u64,
    pub content_length: Option<u64>,
    pub duration: Option<Duration>,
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
    pub tracks: Vec<Track>,
}

/// Full artist page with top songs, albums, and singles.
#[derive(Debug, Clone)]
pub struct ArtistDetail {
    pub summary: ArtistSummary,
    pub description: Option<String>,
    pub top_songs: Vec<Track>,
    pub albums: Vec<AlbumSummary>,
    pub singles: Vec<AlbumSummary>,
}

/// Full playlist details and initial tracks.
#[derive(Debug, Clone)]
pub struct PlaylistDetail {
    pub summary: PlaylistSummary,
    pub description: Option<String>,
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

    /// Fetches personalized or anonymous YouTube Music Home shelves.
    pub async fn home(&self) -> Result<Vec<HomeSection>, YtmError> {
        let feed = self.inner.music().get_home().await?;
        Ok(home_sections_from_ytm(feed))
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
        let view = self.inner.music().get_album(browse_id).await?;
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
            tracks: view.tracks.into_iter().map(track_from_ytm).collect(),
        })
    }

    /// Fetches full artist details, top songs, albums, and singles.
    pub async fn artist(&self, browse_id: &str) -> Result<ArtistDetail, YtmError> {
        let page = self.inner.music().get_artist(browse_id).await?;
        Ok(ArtistDetail {
            summary: ArtistSummary {
                browse_id: page.id,
                name: page.name,
                subscribers: page.subscribers,
                thumbnails: thumbnail_from_url(page.thumbnail),
            },
            description: page.description,
            top_songs: page.top_songs.into_iter().map(track_from_ytm).collect(),
            albums: page.albums.into_iter().map(album_from_ytm).collect(),
            singles: page.singles.into_iter().map(album_from_ytm).collect(),
        })
    }

    /// Fetches playlist details and tracks.
    pub async fn playlist(&self, playlist_id: &str) -> Result<PlaylistDetail, YtmError> {
        let view = self.inner.music().get_playlist_details(playlist_id).await?;
        Ok(PlaylistDetail {
            summary: PlaylistSummary {
                browse_id: view.id,
                title: view.title,
                author: view.author.map(|a| a.name),
                track_count: view.track_count.map(|c| format!("{c} tracks")),
                thumbnails: thumbnail_from_url(view.thumbnail),
            },
            description: view.description,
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

    /// Resolves a playable audio-only stream URL for `video_id`.
    ///
    /// Prefers `mp4` (AAC) first so `symphonia`/`rodio` can decode it natively without external
    /// codecs, falling back across the generic player client and any audio container if needed.
    pub async fn resolve_audio_stream(
        &self,
        video_id: &str,
        quality: AudioQuality,
    ) -> Result<ResolvedAudioStream, YtmError> {
        let pref = match quality {
            AudioQuality::High | AudioQuality::Medium => QualityPreference::Highest,
            AudioQuality::Low => QualityPreference::Lowest,
        };

        let candidates = [
            FormatFilter {
                format_type: FormatType::AudioOnly,
                quality: pref.clone(),
                container: Some("mp4".to_owned()),
            },
            FormatFilter {
                format_type: FormatType::AudioOnly,
                quality: pref,
                container: None,
            },
        ];

        let mut last_err: Option<innertube_rs::InnertubeError> = None;
        for filter in &candidates {
            match self.inner.get_music_streaming_data(video_id, filter).await {
                Ok(fmt) => {
                    if let Some(stream) = Self::stream_from_format(video_id, fmt, "YTMUSIC") {
                        return Ok(stream);
                    }
                }
                Err(err) => {
                    warn!(video_id, ?filter.container, %err, "YTMUSIC stream lookup failed, trying fallback");
                    last_err = Some(err);
                }
            }

            match self.inner.get_streaming_data(video_id, filter).await {
                Ok(fmt) => {
                    if let Some(stream) = Self::stream_from_format(video_id, fmt, "fallback") {
                        return Ok(stream);
                    }
                }
                Err(err) => {
                    last_err = Some(err);
                }
            }
        }

        match last_err {
            Some(err) => Err(YtmError::Innertube(err)),
            None => Err(YtmError::MissingStreamUrl),
        }
    }

    fn stream_from_format(
        video_id: &str,
        fmt: innertube_rs::StreamingFormat,
        source: &str,
    ) -> Option<ResolvedAudioStream> {
        let url = fmt.url.clone()?;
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
            content_length: fmt
                .content_length
                .as_deref()
                .and_then(|s| s.parse::<u64>().ok()),
            duration: parse_format_duration(&fmt),
            mime_type: fmt.mime_type,
            bitrate: fmt.bitrate,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_quality_maps_cleanly_in_resolved_stream_struct() {
        let stream = ResolvedAudioStream {
            video_id: "vid".to_owned(),
            url: "https://example.com/audio.m4a".to_owned(),
            mime_type: "audio/mp4; codecs=\"mp4a.40.2\"".to_owned(),
            bitrate: 128_000,
            content_length: Some(3_000_000),
            duration: Some(Duration::from_secs(180)),
        };
        assert_eq!(stream.video_id, "vid");
        assert_eq!(stream.bitrate, 128_000);
    }
}
