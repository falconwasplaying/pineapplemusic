//! `reqwest`-backed `gpui::http_client::HttpClient` for loading remote YouTube Music artwork.

use std::sync::Arc;

use futures::future::BoxFuture;
use gpui::http_client::http::{self, HeaderValue};
use gpui::http_client::{AsyncBody, HttpClient, RedirectPolicy, Request, Response, Url};

/// Minimal async HTTP client bridging GPUI image requests to `reqwest` + Tokio.
pub struct ReqwestHttpClient {
    runtime: tokio::runtime::Handle,
    client_follow: reqwest::Client,
    client_no_follow: reqwest::Client,
    user_agent: HeaderValue,
}

impl ReqwestHttpClient {
    pub fn new(runtime: tokio::runtime::Handle) -> Arc<Self> {
        let ua = "pineapplemusic/0.1.0";
        let client_follow = reqwest::Client::builder()
            .user_agent(ua)
            .redirect(reqwest::redirect::Policy::limited(10))
            .build()
            .unwrap_or_default();
        let client_no_follow = reqwest::Client::builder()
            .user_agent(ua)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_default();
        Arc::new(Self {
            runtime,
            client_follow,
            client_no_follow,
            user_agent: HeaderValue::from_static(ua),
        })
    }
}

impl HttpClient for ReqwestHttpClient {
    fn type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    fn user_agent(&self) -> Option<&HeaderValue> {
        Some(&self.user_agent)
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        req: Request<AsyncBody>,
    ) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        let runtime = self.runtime.clone();
        let follow = req
            .extensions()
            .get::<RedirectPolicy>()
            .cloned()
            .unwrap_or(RedirectPolicy::FollowAll);
        let client = match follow {
            RedirectPolicy::NoFollow => self.client_no_follow.clone(),
            RedirectPolicy::FollowLimit(_) | RedirectPolicy::FollowAll => {
                self.client_follow.clone()
            }
        };

        Box::pin(async move {
            let (parts, _body) = req.into_parts();
            let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes())?;
            let url = parts.uri.to_string();

            let response_bytes = runtime
                .spawn(async move {
                    let mut builder = client.request(method, &url);
                    for (name, value) in &parts.headers {
                        if let Ok(v) = value.to_str() {
                            builder = builder.header(name.as_str(), v);
                        }
                    }
                    let resp = builder.send().await?;
                    let status = resp.status();
                    let headers = resp.headers().clone();
                    let bytes = resp.bytes().await?;
                    anyhow::Ok((status, headers, bytes))
                })
                .await??;

            let (status, headers, bytes) = response_bytes;
            let mut resp_builder = http::Response::builder().status(status.as_u16());
            for (name, value) in &headers {
                resp_builder = resp_builder.header(name.as_str(), value.as_bytes());
            }
            let body = AsyncBody::from(bytes);
            Ok(resp_builder.body(body)?)
        })
    }
}
