use std::collections::HashMap;
use std::io::{self, Write};
use std::time::{Duration, Instant};

use anyhow::Result;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use html5ever::serialize::{SerializeOpts, TraversalScope};
use rate_limiter::RateLimiter;
use reqwest::Url;
use scraper::{Html, Selector};

use super::image_validation::{ImageLimits, validate_image};
use super::remote_proxy::RemoteHttpTransport;
use super::{remote_download, streaming};
use crate::domain_errors::DomainError;

const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const PREPARATION_TIMEOUT: Duration = Duration::from_secs(120);

pub(super) async fn prepare(
    original: Bytes,
    source_uri: Option<&str>,
    max_bytes: usize,
    trusted_proxy: bool,
    limiter: Option<&dyn RateLimiter>,
    transport: Option<&dyn RemoteHttpTransport>,
) -> Result<Bytes> {
    tokio::time::timeout(PREPARATION_TIMEOUT, async {
        let deadline = Instant::now() + PREPARATION_TIMEOUT;
        let text = std::str::from_utf8(&original)
            .map_err(|_| DomainError::invalid_argument("HTML input must be UTF-8"))?;
        if original.len() > max_bytes {
            return Err(size_error());
        }
        let (sources, base) = image_sources(text, source_uri)?;
        if sources.is_empty() {
            return Ok(original);
        }
        let mut images = HashMap::new();
        let mut encoded_total = 0usize;
        for source in &sources {
            let key = image_key(source, base.as_ref())?;
            if images.contains_key(&key) {
                continue;
            }
            let cap = max_bytes.min(MAX_IMAGE_BYTES);
            let (media_type, bytes) = if key.starts_with("data:") {
                decode_data_image(&key, cap)?
            } else {
                let limiter = limiter.ok_or_else(|| {
                    DomainError::unavailable("URL import rate limiter is unavailable")
                })?;
                let mut remote =
                    remote_download::open_image(&key, cap, trusted_proxy, limiter, transport)
                        .await?;
                let media = remote.media_type.clone();
                let mut sink = streaming::BoundedBytesSink::new(cap);
                streaming::transfer(&mut remote, &mut sink, cap)
                    .await
                    .map_err(|error| {
                        if crate::retry_policy::is_transient(&error) {
                            anyhow::Error::from(DomainError::upstream_timeout(
                                "HTML image body could not be read",
                            ))
                        } else {
                            anyhow::Error::from(DomainError::payload_too_large(
                                "HTML image body exceeded its limit",
                            ))
                        }
                    })?;
                (media, sink.into_bytes())
            };
            let kind = validate_image("html-image", &media_type, &bytes, ImageLimits::new(cap))?;
            let encoded_len = bytes
                .len()
                .checked_add(2)
                .and_then(|len| len.checked_div(3))
                .and_then(|len| len.checked_mul(4))
                .and_then(|len| len.checked_add(kind.media_type().len() + 13))
                .ok_or_else(size_error)?;
            encoded_total = encoded_total
                .checked_add(encoded_len)
                .ok_or_else(size_error)?;
            if encoded_total > max_bytes {
                return Err(size_error());
            }
            let value = format!(
                "data:{};base64,{}",
                kind.media_type(),
                STANDARD.encode(&bytes)
            );
            images.insert(key, value);
            if Instant::now() >= deadline {
                return Err(DomainError::unavailable("HTML image preparation timed out").into());
            }
        }
        serialize_images(text, base.as_ref(), &images, max_bytes, deadline)
    })
    .await
    .map_err(|_| DomainError::unavailable("HTML image preparation timed out"))?
}

fn image_sources(text: &str, source_uri: Option<&str>) -> Result<(Vec<String>, Option<Url>)> {
    let html = Html::parse_document(text);
    let selector = Selector::parse("img[src]").expect("static image selector");
    let sources: Vec<_> = html
        .select(&selector)
        .map(|element| element.attr("src").unwrap_or_default().to_owned())
        .collect();
    if sources.is_empty() {
        return Ok((sources, None));
    }
    let source_base = source_uri.map(remote_download::normalize_url).transpose()?;
    let selector = Selector::parse("base[href]").expect("static base selector");
    for element in html.select(&selector) {
        let href = element.attr("href").unwrap_or_default().trim();
        if href.is_empty() {
            continue;
        }
        let resolved = Url::parse(href)
            .ok()
            .or_else(|| source_base.as_ref()?.join(href).ok());
        if let Some(url) = resolved {
            return Ok((sources, Some(remote_download::normalize_url(url.as_str())?)));
        }
    }
    Ok((sources, source_base))
}

fn image_key(source: &str, base: Option<&Url>) -> Result<String> {
    let source = source.trim();
    if source.starts_with("data:") {
        return Ok(source.to_owned());
    }
    if source.is_empty() {
        return Err(DomainError::invalid_argument("HTML image src is empty").into());
    }
    let resolved = Url::parse(source)
        .ok()
        .or_else(|| base?.join(source).ok())
        .ok_or_else(|| {
            DomainError::invalid_argument("HTML image has no usable absolute HTTPS base")
        })?;
    let mut resolved = remote_download::normalize_url(resolved.as_str())?;
    resolved.set_fragment(None);
    Ok(resolved.to_string())
}

fn decode_data_image(source: &str, cap: usize) -> Result<(String, Bytes)> {
    let (header, data) = source
        .split_once(',')
        .ok_or_else(|| DomainError::invalid_argument("invalid inline HTML image"))?;
    let media = header
        .strip_prefix("data:")
        .and_then(|header| header.strip_suffix(";base64"))
        .ok_or_else(|| DomainError::invalid_argument("HTML data image must use base64"))?;
    if super::LibraryImageKind::from_media_type(media).is_none() {
        return Err(DomainError::invalid_argument("unsupported inline HTML image type").into());
    }
    let max_encoded = cap.saturating_add(2).saturating_div(3).saturating_mul(4);
    if data.len() > max_encoded {
        return Err(size_error());
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| DomainError::invalid_argument("invalid HTML image base64"))?;
    if bytes.len() > cap {
        return Err(size_error());
    }
    Ok((media.to_owned(), Bytes::from(bytes)))
}

fn serialize_images(
    text: &str,
    base: Option<&Url>,
    images: &HashMap<String, String>,
    cap: usize,
    deadline: Instant,
) -> Result<Bytes> {
    let mut html = Html::parse_document(text);
    let selector = Selector::parse("img[src]").expect("static image selector");
    let nodes: Vec<_> = html.select(&selector).map(|element| element.id()).collect();
    let mut total_image_bytes = 0usize;
    for id in nodes {
        let mut node = html.tree.get_mut(id).expect("selected image node");
        let scraper::Node::Element(element) = node.value() else {
            unreachable!("selected image element");
        };
        let key = image_key(element.attr("src").unwrap_or_default(), base)?;
        let value = images.get(&key).expect("prepared image source");
        total_image_bytes = total_image_bytes
            .checked_add(value.len())
            .ok_or_else(size_error)?;
        if total_image_bytes > cap {
            return Err(size_error());
        }
        for (name, attr) in &mut element.attrs {
            if name.local == html5ever::local_name!("src") {
                *attr = value.as_str().into();
            }
        }
    }
    let mut sink = CappedHtmlWriter {
        bytes: Vec::new(),
        cap,
        deadline,
    };
    html5ever::serialize(
        &mut sink,
        &html,
        SerializeOpts {
            scripting_enabled: false,
            traversal_scope: TraversalScope::IncludeNode,
            create_missing_parent: false,
        },
    )
    .map_err(|error| {
        if error.kind() == io::ErrorKind::TimedOut {
            anyhow::Error::from(DomainError::unavailable("HTML image preparation timed out"))
        } else {
            size_error()
        }
    })?;
    Ok(Bytes::from(sink.bytes))
}

struct CappedHtmlWriter {
    bytes: Vec<u8>,
    cap: usize,
    deadline: Instant,
}

impl Write for CappedHtmlWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if Instant::now() >= self.deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "HTML preparation deadline",
            ));
        }
        if bytes.len() > self.cap.saturating_sub(self.bytes.len()) {
            return Err(io::Error::other("HTML conversion size limit"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn size_error() -> anyhow::Error {
    DomainError::payload_too_large("HTML conversion exceeds the upload size limit").into()
}
