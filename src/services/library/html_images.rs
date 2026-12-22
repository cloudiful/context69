use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::time::{Duration, Instant};

use anyhow::Result;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use html5ever::serialize::{SerializeOpts, TraversalScope};
use reqwest::Url;
use scraper::{Html, Node, Selector};
use sha2::{Digest, Sha256};

use super::image_validation::html_image_info;
use super::{remote_download, streaming};
use crate::domain_errors::DomainError;

const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const PREPARATION_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_SOURCES: usize = 32;
const MAX_RECOGNITIONS: usize = 8;
const MAX_PICTURE_TEXT: usize = 256 * 1024;

enum Picture {
    Inline(String),
    Extracted(String),
}

fn decorative(element: &scraper::node::Element) -> bool {
    if element.attr("hidden").is_some() || element.attr("aria-hidden") == Some("true") {
        return true;
    }
    let style = element
        .attr("style")
        .unwrap_or_default()
        .replace(' ', "")
        .to_ascii_lowercase();
    if style.contains("display:none") || style.contains("visibility:hidden") {
        return true;
    }
    ["alt", "class", "id", "src"]
        .iter()
        .filter_map(|attr| element.attr(attr))
        .filter(|value| !value.starts_with("data:"))
        .any(|value| {
            value.contains("二维码")
                || value
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|part| {
                        matches!(
                            part.to_ascii_lowercase().as_str(),
                            "logo"
                                | "qrcode"
                                | "advertisement"
                                | "adv"
                                | "ads"
                                | "advert"
                                | "tracking"
                        )
                    })
        })
}

async fn load_image(
    service: &super::LibraryService,
    key: &str,
    cap: usize,
    trusted_proxy: bool,
) -> Result<Bytes> {
    if key.starts_with("data:") {
        return decode_data_image(key, cap);
    }
    let limiter = service
        .url_import_runtime
        .limiter()
        .ok_or_else(|| DomainError::unavailable("URL import rate limiter is unavailable"))?;
    let mut remote = remote_download::open_image(
        key,
        cap,
        trusted_proxy,
        limiter.as_ref(),
        service.remote_transport.as_deref(),
    )
    .await?;
    let mut sink = streaming::BoundedBytesSink::new(cap);
    streaming::transfer(&mut remote, &mut sink, cap).await?;
    Ok(sink.into_bytes())
}

pub(super) async fn prepare(
    original: Bytes,
    source_uri: Option<&str>,
    service: &super::LibraryService,
    item: &crate::db::ClaimedItem,
    config: &crate::docling::DoclingConfig,
) -> Result<(Bytes, Option<u64>)> {
    let max_bytes = service.max_upload_size_bytes;
    let deadline = Instant::now() + PREPARATION_TIMEOUT.min(config.connection.task_timeout);
    let text = std::str::from_utf8(&original)
        .map_err(|_| DomainError::invalid_argument("HTML input must be UTF-8"))?;
    if original.len() > max_bytes {
        return Err(size_error());
    }
    let (sources, base) = image_sources(text, source_uri);
    if sources.is_empty() {
        return Ok((original, Some(0)));
    }
    let trusted_proxy = service.settings.trusted_proxy_enabled().await?;
    let client = if config.effective_do_picture_description() {
        None
    } else {
        Some(super::ingest_documents::docling_client_for_config(config)?)
    };
    let mut processing = Some(0u64);
    let mut recognized = HashSet::new();
    let mut images = HashMap::new();
    let mut encoded_total = 0usize;
    let mut attempted = HashSet::new();
    for source in &sources {
        if Instant::now() >= deadline {
            break;
        }
        let Ok(key) = image_key(source, base.as_ref()) else {
            continue;
        };
        if !attempted.insert(key.clone()) {
            continue;
        }
        let cap = max_bytes.saturating_sub(encoded_total).min(MAX_IMAGE_BYTES);
        if cap == 0 || attempted.len() > MAX_SOURCES {
            break;
        }
        let fetch = async {
            let bytes = load_image(service, &key, cap, trusted_proxy).await?;
            let (media_type, dimensions) = html_image_info(&bytes, cap)?;
            Ok::<_, anyhow::Error>((bytes, media_type, dimensions))
        };
        let (bytes, media_type, dimensions) =
            match tokio::time::timeout_at(deadline.into(), fetch).await {
                Ok(Ok(value)) => value,
                Ok(Err(_)) => {
                    tracing::warn!("skipping unavailable or invalid HTML image");
                    continue;
                }
                Err(_) => break,
            };
        let encoded_len = if client.is_some() {
            bytes.len()
        } else {
            bytes.len().div_ceil(3) * 4 + media_type.len() + 13
        };
        if encoded_len > max_bytes.saturating_sub(encoded_total) {
            continue;
        }
        encoded_total += encoded_len;
        if let Some(client) = &client {
            if dimensions.width.max(dimensions.height) < 240
                || dimensions.width.min(dimensions.height) < 48
                || !recognized.insert(Sha256::digest(&bytes))
            {
                continue;
            }
            let conversion = async {
                let _permit = service.acquire_docling_permit().await?;
                if let Some(execution) = item.execution_context()
                    && service.db.execution_pause_requested(&execution).await?
                {
                    return Err(DomainError::unavailable("HTML image processing paused").into());
                }
                if !service
                    .db
                    .get_docling_work_item(item.id)
                    .await?
                    .is_some_and(|work| {
                        work.status == "running" && work.lease_token == Some(item.lease_token)
                    })
                {
                    return Err(DomainError::unavailable("HTML image task lease lost").into());
                }
                let seconds = deadline
                    .saturating_duration_since(Instant::now())
                    .min(crate::docling::request_timeout(config))
                    .as_secs()
                    .max(1);
                Ok::<_, anyhow::Error>(client.convert_image(bytes, media_type, seconds).await)
            };
            let Ok(result) = tokio::time::timeout_at(deadline.into(), conversion).await else {
                break;
            };
            match result? {
                Ok(document) => {
                    processing =
                        processing.and_then(|total| total.checked_add(document.processing_ms?));
                    if let Some(md) = document.markdown.filter(|md| {
                        !md.trim().is_empty()
                            && md.trim() != "<!-- image -->"
                            && md.len() <= MAX_PICTURE_TEXT
                    }) {
                        images.insert(key, Picture::Extracted(md));
                    }
                }
                Err(error) => {
                    tracing::warn!(item_id = %item.id, "Docling could not extract HTML image text");
                    if crate::retry_policy::is_transient(&error.into()) {
                        break;
                    }
                }
            }
            if recognized.len() >= MAX_RECOGNITIONS {
                break;
            }
            continue;
        }
        let value = format!("data:{media_type};base64,{}", STANDARD.encode(&bytes));
        images.insert(key, Picture::Inline(value));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let output = serialize_images(text, base.as_ref(), images, max_bytes, deadline)
        .or_else(|_| serialize_images(text, base.as_ref(), HashMap::new(), max_bytes, deadline))?;
    Ok((output, processing))
}

fn image_sources(text: &str, source_uri: Option<&str>) -> (Vec<String>, Option<Url>) {
    let html = Html::parse_document(text);
    let selector = Selector::parse("img[src]").expect("static image selector");
    let sources: Vec<_> = html
        .select(&selector)
        .map(|element| {
            if decorative(element.value()) {
                String::new()
            } else {
                element.attr("src").unwrap_or_default().to_owned()
            }
        })
        .collect();
    if sources.is_empty() {
        return (sources, None);
    }
    let source_base = source_uri.and_then(|uri| remote_download::normalize_url(uri).ok());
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
            return (sources, remote_download::normalize_url(url.as_str()).ok());
        }
    }
    (sources, source_base)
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

fn decode_data_image(source: &str, cap: usize) -> Result<Bytes> {
    let (header, data) = source
        .split_once(',')
        .ok_or_else(|| DomainError::invalid_argument("invalid inline HTML image"))?;
    let media = header
        .strip_prefix("data:")
        .and_then(|header| header.strip_suffix(";base64"))
        .ok_or_else(|| DomainError::invalid_argument("HTML data image must use base64"))?;
    if !media.to_ascii_lowercase().starts_with("image/") {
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
    Ok(Bytes::from(bytes))
}

fn serialize_images(
    text: &str,
    base: Option<&Url>,
    mut images: HashMap<String, Picture>,
    cap: usize,
    deadline: Instant,
) -> Result<Bytes> {
    let mut html = Html::parse_document(text);
    let selector = Selector::parse("img[src]").expect("static image selector");
    let nodes: Vec<_> = html.select(&selector).map(|element| element.id()).collect();
    for id in nodes {
        let mut node = html.tree.get_mut(id).expect("selected image node");
        let scraper::Node::Element(element) = node.value() else {
            unreachable!("selected image element");
        };
        if decorative(element) {
            node.detach();
            continue;
        }
        let picture = image_key(element.attr("src").unwrap_or_default(), base)
            .ok()
            .and_then(|key| images.remove(&key));
        let alt = element.attr("alt").unwrap_or_default().to_owned();
        match picture {
            Some(Picture::Inline(value)) => {
                for (name, attr) in &mut element.attrs {
                    if name.local == html5ever::local_name!("src") {
                        *attr = value.as_str().into();
                    }
                }
            }
            Some(Picture::Extracted(md)) => {
                let name = html5ever::QualName::new(
                    None,
                    html5ever::ns!(html),
                    html5ever::local_name!("pre"),
                );
                *node.value() = Node::Element(scraper::node::Element::new(name, vec![]));
                node.append(Node::Text(scraper::node::Text {
                    text: format!("{alt}\n{md}").into(),
                }));
            }
            None => *node.value() = Node::Text(scraper::node::Text { text: alt.into() }),
        }
    }
    serialize(&html, cap, deadline)
}

fn serialize(html: &Html, cap: usize, deadline: Instant) -> Result<Bytes> {
    let mut sink = CappedHtmlWriter {
        bytes: Vec::new(),
        cap,
        deadline,
    };
    html5ever::serialize(
        &mut sink,
        html,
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
